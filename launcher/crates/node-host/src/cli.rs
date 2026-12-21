use std::ffi::OsString;
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};

use clap::Parser;
use launcher_core::brand::BrandRealm;
use launcher_core::types::PlayMode;
use node_supervisor::{
    DiscoveryOverrides, EnrollmentMode, NodeConfig, StartParams, MAX_GAME_SLOTS, MAX_SEATS,
    MIN_GAME_SLOTS, MIN_SEATS,
};

pub const DEFAULT_PASSWORD_ENV: &str = "NODE_HOST_PASSWORD";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrollmentOverrides {
    pub realm_host: Option<String>,
    pub realm_port: Option<u16>,
    pub realm_ca: Option<PathBuf>,
    pub realm_spki_pin: Vec<String>,
    pub cookie_path: Option<PathBuf>,
    pub password_env: Option<String>,
}

fn parse_realm_port(text: &str, input: &str) -> Result<u16, String> {
    match text.parse::<u16>() {
        Ok(port) if port != 0 && text.bytes().all(|b| b.is_ascii_digit()) => Ok(port),
        _ => Err(format!(
            "invalid --realm-host {input:?}: port must be between 1 and 65535"
        )),
    }
}

pub fn parse_realm_host(input: &str) -> Result<(String, Option<u16>), String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("--realm-host must not be empty".to_owned());
    }
    if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(
            "--realm-host must be a non-empty host name without whitespace or control characters"
                .to_owned(),
        );
    }
    if let Some(rest) = text.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return Err(format!("invalid --realm-host {input:?}: unclosed '['"));
        };
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(format!(
                "invalid --realm-host {input:?}: bracketed host must be a valid IPv6 address"
            ));
        }
        let port = match after {
            "" => None,
            _ => {
                let Some(port_text) = after.strip_prefix(':') else {
                    return Err(format!(
                        "invalid --realm-host {input:?}: unexpected trailing characters after ']'"
                    ));
                };
                Some(parse_realm_port(port_text, input)?)
            }
        };
        return Ok((host.to_owned(), port));
    }
    if text.contains(['[', ']']) {
        return Err(format!("invalid --realm-host {input:?}: malformed brackets"));
    }
    match text.matches(':').count() {
        0 => Ok((text.to_owned(), None)),
        1 => {
            let (host, port_text) = text.split_once(':').expect("one colon");
            if host.is_empty() {
                return Err(format!("invalid --realm-host {input:?}: missing host before ':'"));
            }
            Ok((host.to_owned(), Some(parse_realm_port(port_text, input)?)))
        }
        _ => {
            if text.parse::<Ipv6Addr>().is_ok() {
                Ok((text.to_owned(), None))
            } else {
                Err(format!(
                    "invalid --realm-host {input:?}: malformed IPv6 address (use [addr]:port to include a port)"
                ))
            }
        }
    }
}

impl EnrollmentOverrides {
    pub fn scrub_env_vars(&self) -> Vec<String> {
        self.password_env
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_owned()])
            .unwrap_or_default()
    }

    pub fn apply_to_start_params(&self, params: &mut StartParams) -> Result<(), String> {
        if self.realm_host.is_some() || self.realm_port.is_some() {
            if let Some(realm) = params.realm.as_mut() {
                if let Some(raw_host) = &self.realm_host {
                    let (host, embedded_port) = parse_realm_host(raw_host)?;
                    realm.host = host;
                    if let Some(port) = self.realm_port.or(embedded_port) {
                        realm.port = Some(port);
                    }
                } else if let Some(port) = self.realm_port {
                    realm.port = Some(port);
                }
            } else if let Some(raw_host) = self
                .realm_host
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    params
                        .discovered
                        .realm_host
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
            {
                let (host, embedded_port) = parse_realm_host(raw_host)?;
                params.realm = Some(BrandRealm {
                    name: String::new(),
                    host,
                    port: self.realm_port.or(embedded_port),
                    rust_gateway: true,
                    d2r: true,
                    quic_only: true,
                    ca_cert: None,
                    spki_pins: Vec::new(),
                    default_mode: PlayMode::default(),
                });
            }
        }

        if let Some(ca_path) = &self.realm_ca {
            let bytes = std::fs::read(ca_path)
                .map_err(|e| format!("failed to read --realm-ca {}: {e}", ca_path.display()))?;
            params.realm_ca_pem_override = Some(bytes);
        }

        if !self.realm_spki_pin.is_empty() {
            let mut pins = Vec::with_capacity(self.realm_spki_pin.len());
            for pin in &self.realm_spki_pin {
                pins.push(parse_sha256_hex(pin)?);
            }
            params.spki_pins_override = pins;
        }

        if let Some(cookie_path) = &self.cookie_path {
            params.cookie_inputs.cookie_path = Some(cookie_path.clone());
        }

        for var in self.scrub_env_vars() {
            if !params.scrub_env_vars.iter().any(|existing| existing == &var) {
                params.scrub_env_vars.push(var);
            }
        }

        Ok(())
    }
}

fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_sha256_hex(raw: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 {
        return Err(format!(
            "--realm-spki-pin {raw:?} must be 64 hexadecimal characters"
        ));
    }
    let bytes = trimmed.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(format!(
            "--realm-spki-pin {raw:?} must be 64 hexadecimal characters"
        ));
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(pairs) {
        let hi = decode_hex_nibble(pair[0]).ok_or_else(|| {
            format!("--realm-spki-pin {raw:?} must be 64 hexadecimal characters")
        })?;
        let lo = decode_hex_nibble(pair[1]).ok_or_else(|| {
            format!("--realm-spki-pin {raw:?} must be 64 hexadecimal characters")
        })?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, Parser)]
#[command(
    name = "node-host",
    version,
    about = "Standalone game server host for player-hosted realm nodes"
)]
pub struct CliArgs {
    #[arg(long, help = "Run in headless CLI mode without opening a window")]
    pub headless: bool,

    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "account",
        help = "Path to the node link bundle file (operator bundle mode)"
    )]
    pub bundle: Option<PathBuf>,

    #[arg(
        long,
        value_name = "NAME",
        conflicts_with = "bundle",
        help = "Realm account name for community auto-enrollment"
    )]
    pub account: Option<String>,

    #[arg(
        long,
        value_name = "VAR",
        default_value = DEFAULT_PASSWORD_ENV,
        help = "Environment variable holding the realm password (never pass passwords as CLI flags)"
    )]
    pub password_env: String,

    #[arg(
        long,
        default_value_t = false,
        help = "Read the realm password from stdin (one line, trailing newline trimmed)"
    )]
    pub password_stdin: bool,

    #[arg(long, value_name = "HOST", help = "Override realm gateway host for community enrollment")]
    pub realm_host: Option<String>,

    #[arg(
        long,
        value_name = "PORT",
        value_parser = clap::value_parser!(u16).range(1..=65535),
        help = "Override realm gateway port (1-65535) for community enrollment"
    )]
    pub realm_port: Option<u16>,

    #[arg(
        long,
        value_name = "PATH",
        help = "Override realm CA certificate PEM path for community enrollment"
    )]
    pub realm_ca: Option<PathBuf>,

    #[arg(
        long = "realm-spki-pin",
        value_name = "HEX64",
        help = "Override realm gateway SPKI SHA-256 pin (64 hex chars; repeatable)"
    )]
    pub realm_spki_pin: Vec<String>,

    #[arg(
        long,
        value_name = "PATH",
        help = "Override Battle.net D2R ownership cookie path for community enrollment"
    )]
    pub cookie_path: Option<PathBuf>,

    #[arg(long, value_name = "SLUG", help = "Region slug for this server node")]
    pub region: Option<String>,

    #[arg(long, value_name = "NAME", help = "Display label for this server node")]
    pub label: Option<String>,

    #[arg(
        long,
        value_name = "PORT",
        value_parser = clap::value_parser!(u16).range(1..=65535),
        help = "UDP listen port (1-65535, default 4000)"
    )]
    pub port: Option<u16>,

    #[arg(
        long,
        value_name = "SEATS",
        value_parser = clap::value_parser!(u16).range(MIN_SEATS as i64..=MAX_SEATS as i64),
        help = "Maximum total player seats (8-64)"
    )]
    pub max_seats: Option<u16>,

    #[arg(
        long,
        value_name = "SLOTS",
        value_parser = clap::value_parser!(u16).range(MIN_GAME_SLOTS as i64..=MAX_GAME_SLOTS as i64),
        help = "Maximum concurrent game slots (1-64)"
    )]
    pub game_slots: Option<u16>,

    #[arg(long, value_name = "PATH", help = "Override Diablo II: Resurrected data directory")]
    pub d2r_dir: Option<PathBuf>,

    #[arg(long, value_name = "PATH", help = "Override mod directory passed to d2-server")]
    pub mods_dir: Option<PathBuf>,

    #[arg(long, value_name = "PATH", help = "Override launcher mod install directory")]
    pub install_dir: Option<PathBuf>,

    #[arg(long, value_name = "PATH", help = "Override launcher data directory")]
    pub data_dir: Option<PathBuf>,

    #[arg(long, value_name = "PATH", help = "Path to a brand.json override file")]
    pub brand: Option<PathBuf>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            headless: false,
            bundle: None,
            account: None,
            password_env: DEFAULT_PASSWORD_ENV.to_owned(),
            password_stdin: false,
            realm_host: None,
            realm_port: None,
            realm_ca: None,
            realm_spki_pin: Vec::new(),
            cookie_path: None,
            region: None,
            label: None,
            port: None,
            max_seats: None,
            game_slots: None,
            d2r_dir: None,
            mods_dir: None,
            install_dir: None,
            data_dir: None,
            brand: None,
        }
    }
}

impl CliArgs {
    pub fn discovery_overrides(&self) -> DiscoveryOverrides {
        DiscoveryOverrides {
            data_dir: self.data_dir.clone(),
            install_dir: self.install_dir.clone(),
            d2r_dir: self.d2r_dir.clone(),
            mods_dir: self.mods_dir.clone(),
        }
    }

    pub fn enrollment_overrides(&self) -> EnrollmentOverrides {
        let password_env = self.password_env.trim();
        EnrollmentOverrides {
            realm_host: self.realm_host.clone(),
            realm_port: self.realm_port,
            realm_ca: self.realm_ca.clone(),
            realm_spki_pin: self.realm_spki_pin.clone(),
            cookie_path: self.cookie_path.clone(),
            password_env: (!password_env.is_empty()).then(|| password_env.to_owned()),
        }
    }

    pub fn resolve_enrollment_mode(&self, saved_bundle_path: Option<&Path>) -> EnrollmentMode {
        if self.bundle.is_some() {
            EnrollmentMode::BundleFile
        } else if self.account.is_some() {
            EnrollmentMode::CommunityAutoEnroll
        } else if saved_bundle_path.is_some() {
            EnrollmentMode::BundleFile
        } else {
            EnrollmentMode::CommunityAutoEnroll
        }
    }

    pub fn apply_to_config(&self, cfg: &mut NodeConfig) {
        if self.headless {
            cfg.headless = true;
        }
        if let Some(bundle) = &self.bundle {
            cfg.bundle_path = Some(bundle.clone());
        }
        if let Some(region) = &self.region {
            cfg.region = region.trim().to_owned();
        }
        if let Some(label) = &self.label {
            cfg.label = label.trim().to_owned();
        }
        if let Some(port) = self.port {
            cfg.listen_port = port;
        }
        if let Some(max_seats) = self.max_seats {
            cfg.max_seats = max_seats;
        }
        if let Some(game_slots) = self.game_slots {
            cfg.game_slots = game_slots;
        }
        if let Some(d2r_dir) = &self.d2r_dir {
            cfg.d2r_dir_override = Some(d2r_dir.clone());
        }
        if let Some(mods_dir) = &self.mods_dir {
            cfg.mods_dir_override = Some(mods_dir.clone());
        }
        if let Some(install_dir) = &self.install_dir {
            cfg.install_dir_override = Some(install_dir.clone());
        }
        if let Some(data_dir) = &self.data_dir {
            cfg.data_dir_override = Some(data_dir.clone());
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.bundle.is_some() && self.account.is_some() {
            return Err(
                "--bundle and --account cannot be used together; choose operator bundle mode or community auto-enrollment"
                    .to_owned(),
            );
        }
        if let Some(account) = &self.account {
            if account.trim().is_empty() || account.chars().any(char::is_control) {
                return Err(
                    "--account must be a non-empty account name without control characters"
                        .to_owned(),
                );
            }
        }
        if self.password_env.trim().is_empty()
            || self
                .password_env
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '=')
        {
            return Err("--password-env must be a non-empty environment variable name".to_owned());
        }
        if let Some(host) = &self.realm_host {
            if host.trim().is_empty()
                || host.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(
                    "--realm-host must be a non-empty host name without whitespace or control characters"
                        .to_owned(),
                );
            }
            parse_realm_host(host)?;
        }
        if let Some(port) = self.realm_port {
            if port == 0 {
                return Err("--realm-port must be between 1 and 65535".to_owned());
            }
        }
        for pin in &self.realm_spki_pin {
            parse_sha256_hex(pin)?;
        }
        if let Some(port) = self.port {
            if port == 0 {
                return Err("--port must be between 1 and 65535".to_owned());
            }
        }
        if let Some(seats) = self.max_seats {
            if !(MIN_SEATS..=MAX_SEATS).contains(&seats) {
                return Err(format!("--max-seats must be between {MIN_SEATS} and {MAX_SEATS}"));
            }
        }
        if let Some(slots) = self.game_slots {
            if !(MIN_GAME_SLOTS..=MAX_GAME_SLOTS).contains(&slots) {
                return Err(format!(
                    "--game-slots must be between {MIN_GAME_SLOTS} and {MAX_GAME_SLOTS}"
                ));
            }
        }
        if let Some(region) = &self.region {
            if region.chars().any(char::is_control) {
                return Err("--region must not contain control characters".to_owned());
            }
        }
        if let Some(label) = &self.label {
            if label.chars().any(char::is_control) {
                return Err("--label must not contain control characters".to_owned());
            }
        }
        Ok(())
    }
}

pub fn should_attach_console(args: &[OsString]) -> bool {
    args.iter().skip(1).any(|arg| {
        matches!(
            arg.to_str(),
            Some("--headless" | "--help" | "-h" | "--version" | "-V")
        )
    })
}

#[cfg(test)]
mod tests {
    use launcher_core::brand::Brand;
    use node_supervisor::discover;

    use super::*;

    fn sample_start_params(with_realm: bool) -> StartParams {
        let tmp = tempfile::tempdir().unwrap();
        let brand = Brand::embedded().unwrap();
        let overrides = DiscoveryOverrides {
            data_dir: Some(tmp.path().join("data")),
            ..DiscoveryOverrides::default()
        };
        let mut discovered = discover(&brand, &overrides).unwrap();
        if !with_realm {
            discovered.realm = None;
            discovered.realm_host = None;
        }
        StartParams::new(NodeConfig::default(), discovered)
    }

    #[test]
    fn enrollment_overrides_pushes_custom_password_env_to_scrub_list_without_duplicates() {
        let env_var = "CUSTOM_REALM_PW";
        let cli = CliArgs {
            password_env: env_var.to_owned(),
            ..CliArgs::default()
        };
        let overrides = cli.enrollment_overrides();
        assert_eq!(overrides.password_env.as_deref(), Some("CUSTOM_REALM_PW"));

        let mut params = sample_start_params(true);
        overrides.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.scrub_env_vars, vec!["CUSTOM_REALM_PW".to_owned()]);

        overrides.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.scrub_env_vars, vec!["CUSTOM_REALM_PW".to_owned()]);
    }

    #[test]
    fn enrollment_overrides_normalizes_bracketed_ipv6_and_host_port() {
        let mut params = sample_start_params(true);
        params.realm.as_mut().unwrap().port = Some(6112);

        let ov = EnrollmentOverrides {
            realm_host: Some("[::1]".to_owned()),
            ..EnrollmentOverrides::default()
        };
        ov.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.realm.as_ref().unwrap().host, "::1");
        assert_eq!(params.realm.as_ref().unwrap().port, Some(6112));

        let ov_v6_port = EnrollmentOverrides {
            realm_host: Some("[::1]:6115".to_owned()),
            ..EnrollmentOverrides::default()
        };
        ov_v6_port.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.realm.as_ref().unwrap().host, "::1");
        assert_eq!(params.realm.as_ref().unwrap().port, Some(6115));

        let ov_v6_override_port = EnrollmentOverrides {
            realm_host: Some("[2001:db8::1]:6115".to_owned()),
            realm_port: Some(6116),
            ..EnrollmentOverrides::default()
        };
        ov_v6_override_port.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.realm.as_ref().unwrap().host, "2001:db8::1");
        assert_eq!(params.realm.as_ref().unwrap().port, Some(6116));

        let ov_host_port = EnrollmentOverrides {
            realm_host: Some("realm.example.test:6120".to_owned()),
            ..EnrollmentOverrides::default()
        };
        ov_host_port.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.realm.as_ref().unwrap().host, "realm.example.test");
        assert_eq!(params.realm.as_ref().unwrap().port, Some(6120));

        let ov_host_port_explicit = EnrollmentOverrides {
            realm_host: Some("127.0.0.1:6120".to_owned()),
            realm_port: Some(6121),
            ..EnrollmentOverrides::default()
        };
        ov_host_port_explicit.apply_to_start_params(&mut params).unwrap();
        assert_eq!(params.realm.as_ref().unwrap().host, "127.0.0.1");
        assert_eq!(params.realm.as_ref().unwrap().port, Some(6121));

        let mut no_realm = sample_start_params(false);
        ov_v6_port.apply_to_start_params(&mut no_realm).unwrap();
        assert_eq!(
            no_realm.realm.as_ref().map(|r| (r.host.as_str(), r.port)),
            Some(("::1", Some(6115)))
        );

        let mut bare_v6 = sample_start_params(true);
        EnrollmentOverrides {
            realm_host: Some("::1".to_owned()),
            ..EnrollmentOverrides::default()
        }
        .apply_to_start_params(&mut bare_v6)
        .unwrap();
        assert_eq!(bare_v6.realm.as_ref().unwrap().host, "::1");
    }

    #[test]
    fn parse_realm_host_rejects_malformed_inputs() {
        for bad in [
            "",
            "[::1",
            "[not-ipv6]",
            "[::1]:0",
            "[::1]:abc",
            "[::1]extra",
            ":6115",
            "realm.example.test:0",
            "realm.example.test:99999",
            "not:an:ipv6",
            "2001:db8:0:0:0:0:0:1:6115",
            "bad]host",
        ] {
            assert!(parse_realm_host(bad).is_err(), "expected {bad:?} to fail");
        }
    }
}
