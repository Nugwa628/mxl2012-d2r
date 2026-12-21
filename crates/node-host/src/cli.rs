use std::ffi::OsString;
use std::path::PathBuf;

use clap::Parser;
use node_supervisor::{
    DiscoveryOverrides, NodeConfig, MAX_GAME_SLOTS, MAX_SEATS, MIN_GAME_SLOTS, MIN_SEATS,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Parser)]
#[command(
    name = "node-host",
    version,
    about = "Standalone game server host for player-hosted realm nodes"
)]
pub struct CliArgs {
    #[arg(long, help = "Run in headless CLI mode without opening a window")]
    pub headless: bool,

    #[arg(long, value_name = "PATH", help = "Path to the node link bundle file")]
    pub bundle: Option<PathBuf>,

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

impl CliArgs {
    pub fn discovery_overrides(&self) -> DiscoveryOverrides {
        DiscoveryOverrides {
            data_dir: self.data_dir.clone(),
            install_dir: self.install_dir.clone(),
            d2r_dir: self.d2r_dir.clone(),
            mods_dir: self.mods_dir.clone(),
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
