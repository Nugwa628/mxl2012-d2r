//! Product identity (`brand.json`): every name, URL and folder comes from here, never from code.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::types::PlayMode;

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
    /// Name of a crash report in front of its time stamp; `<archiveBase>-report` when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub report_base: String,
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
    /// Optional online realm; without it Play is offline only and no realm UI is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm: Option<BrandRealm>,
}

/// The `realm` section of `brand.json`: where Play connects online and how the client trusts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrandRealm {
    /// Shown in the launcher; the host when empty.
    #[serde(default)]
    pub name: String,
    /// DNS name or IPv4 address, no port and no scheme.
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// `--rust-gateway`: the realm speaks the Rust gateway protocol.
    #[serde(default = "yes")]
    pub rust_gateway: bool,
    /// `--d2r`: the realm runs D2R (3.4) rules; needs `rustGateway`.
    #[serde(default = "yes")]
    pub d2r: bool,
    /// `--quic-only`: never fall back to TCP; needs `caCert`.
    #[serde(default)]
    pub quic_only: bool,
    /// Realm CA root (PEM file) relative to the install folder; the client's `--realm-ca-cert`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<String>,
    /// SHA-256 of the gateway leaf SPKI (64 lower-case hex), the client's `--realm-spki-pin`; needs `caCert`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spki_pins: Vec<String>,
    /// The mode used until the player picks one.
    #[serde(default)]
    pub default_mode: PlayMode,
}

fn yes() -> bool {
    true
}

pub const MAX_SPKI_PINS: usize = 4;

impl BrandRealm {
    /// The label shown to the player.
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.host
        } else {
            &self.name
        }
    }

    /// The client's `--server` value: `host` or `host:port`.
    pub fn server(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(Error::Brand(m));
        if self.name.chars().any(char::is_control) {
            return bad("realm.name must not contain control characters".to_string());
        }
        if !is_realm_host(&self.host) {
            return bad(format!("realm.host '{}' must be a DNS name or IPv4 address without port or scheme", self.host));
        }
        if self.port == Some(0) {
            return bad("realm.port must be 1-65535".to_string());
        }
        if self.d2r && !self.rust_gateway {
            return bad("realm.d2r requires realm.rustGateway".to_string());
        }
        if let Some(path) = &self.ca_cert {
            if !is_safe_rel_path(path) || !has_cert_extension(path) {
                return bad(format!("realm.caCert '{path}' must be a safe relative path to a .pem or .crt file"));
            }
        }
        if self.quic_only && self.ca_cert.is_none() {
            return bad("realm.quicOnly requires realm.caCert (the client fails closed without a realm CA root)".to_string());
        }
        if !self.quic_only && (self.ca_cert.is_some() || !self.spki_pins.is_empty()) {
            return bad("realm.caCert and realm.spkiPins only apply with realm.quicOnly".to_string());
        }
        if self.spki_pins.len() > MAX_SPKI_PINS {
            return bad(format!("realm.spkiPins allows at most {MAX_SPKI_PINS} pins"));
        }
        for (i, pin) in self.spki_pins.iter().enumerate() {
            if !is_sha256_hex(pin) {
                return bad(format!("realm.spkiPins entry '{pin}' must be 64 lower-case hex characters"));
            }
            if self.spki_pins[..i].contains(pin) {
                return bad(format!("realm.spkiPins entry '{pin}' is listed twice"));
            }
        }
        Ok(())
    }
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
    /// Where a player drops a crash report, for example a chat invite; without it there is no such button.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub report_channel: String,
    /// Where the launcher uploads a crash report when the player presses Send; without it there is no such button.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub report_upload: String,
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

    pub fn report_name_base(&self) -> String {
        if self.report_base.is_empty() {
            format!("{}-report", self.archive_base)
        } else {
            self.report_base.clone()
        }
    }

    /// The mode Play uses given the player's saved choice: the choice, else the realm default; offline without a realm.
    pub fn play_mode(&self, saved: Option<PlayMode>) -> PlayMode {
        self.realm.as_ref().map_or(PlayMode::Offline, |realm| saved.unwrap_or(realm.default_mode))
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
        if !self.report_base.is_empty() && !is_safe_segment(&self.report_base) {
            return bad(format!("reportBase '{}' must be a single safe path segment", self.report_base));
        }
        if !self.links.report_channel.is_empty() {
            check_report_channel(&self.links.report_channel)?;
        }
        if !self.links.report_upload.is_empty() {
            check_report_upload(&self.links.report_upload)?;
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
        if let Some(realm) = &self.realm {
            realm.validate()?;
        }
        Ok(())
    }
}

/// The link is opened by players, so it is a page: a webhook address is a secret and is refused.
fn check_report_channel(link: &str) -> Result<()> {
    let url = url::Url::parse(link).map_err(|e| Error::Brand(format!("links.reportChannel: {e}")))?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Brand("links.reportChannel must be a plain https:// link".to_string()));
    }
    if url.path().to_ascii_lowercase().contains("/webhooks") {
        return Err(Error::Brand("links.reportChannel must not be a webhook".to_string()));
    }
    Ok(())
}

/// Every launcher carries this address, so it is our own service and never a webhook; `http://` only for this PC.
fn check_report_upload(link: &str) -> Result<()> {
    let bad = |why: &str| Err(Error::Brand(format!("links.reportUpload {why}")));
    let url = url::Url::parse(link).map_err(|e| Error::Brand(format!("links.reportUpload: {e}")))?;
    let secure = url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    if !secure || !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return bad("must be a plain https:// address");
    }
    if !url.path().ends_with('/') {
        return bad("must end with '/'");
    }
    if url.path().to_ascii_lowercase().contains("/webhooks") {
        return bad("must not be a webhook");
    }
    Ok(())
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

fn has_cert_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".pem", ".crt"].iter().any(|ext| lower.ends_with(ext))
}

/// An RFC 1123 host name (labels of letters, digits and inner hyphens) or a dotted IPv4 address.
fn is_realm_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return host.parse::<std::net::Ipv4Addr>().is_ok();
    }
    host.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn is_safe_rel_path(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('/') && !s.contains('\\') && s.split('/').all(is_safe_segment)
}
