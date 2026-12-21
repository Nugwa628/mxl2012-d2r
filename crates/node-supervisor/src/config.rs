use std::collections::BTreeMap;
use std::path::PathBuf;

use launcher_core::types::HostNodeSettings;
use serde::{Deserialize, Serialize};

pub const MIN_SEATS: u16 = 8;
pub const MAX_SEATS: u16 = 64;
pub const DEFAULT_MAX_SEATS: u16 = 32;
pub const MIN_GAME_SLOTS: u16 = 1;
pub const MAX_GAME_SLOTS: u16 = 64;
pub const DEFAULT_GAME_SLOTS: u16 = 8;
pub const DEFAULT_LISTEN_PORT: u16 = 4000;
const MAX_SEATS_PER_GAME: u16 = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeConfig {
    pub region: String,
    pub label: String,
    pub max_seats: u16,
    pub game_slots: u16,
    pub listen_port: u16,
    pub auto_start: bool,
    pub bundle_path: Option<PathBuf>,
    pub headless: bool,
    pub d2r_dir_override: Option<PathBuf>,
    pub mods_dir_override: Option<PathBuf>,
    pub install_dir_override: Option<PathBuf>,
    pub data_dir_override: Option<PathBuf>,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            region: String::new(),
            label: String::new(),
            max_seats: DEFAULT_MAX_SEATS,
            game_slots: DEFAULT_GAME_SLOTS,
            listen_port: DEFAULT_LISTEN_PORT,
            auto_start: false,
            bundle_path: None,
            headless: false,
            d2r_dir_override: None,
            mods_dir_override: None,
            install_dir_override: None,
            data_dir_override: None,
        }
    }
}

impl From<&HostNodeSettings> for NodeConfig {
    fn from(settings: &HostNodeSettings) -> Self {
        Self {
            region: settings.region.clone(),
            label: settings.label.clone(),
            max_seats: settings.max_seats.clamp(MIN_SEATS, MAX_SEATS),
            game_slots: settings.game_slots.clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS),
            listen_port: if settings.listen_port == 0 {
                DEFAULT_LISTEN_PORT
            } else {
                settings.listen_port
            },
            auto_start: settings.auto_start,
            bundle_path: settings.bundle_path.clone(),
            ..Self::default()
        }
    }
}

impl NodeConfig {
    pub fn to_host_node_settings(&self) -> HostNodeSettings {
        HostNodeSettings {
            region: self.region.clone(),
            label: self.label.clone(),
            max_seats: self.max_seats.clamp(MIN_SEATS, MAX_SEATS),
            game_slots: self.game_slots.clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS),
            listen_port: if self.listen_port == 0 {
                DEFAULT_LISTEN_PORT
            } else {
                self.listen_port
            },
            auto_start: self.auto_start,
            bundle_path: self.bundle_path.clone(),
            extra: BTreeMap::new(),
        }
    }

    pub fn effective_slots_and_seats(&self) -> (u16, u16) {
        let clamped = self.max_seats.clamp(MIN_SEATS, MAX_SEATS);
        let eff_slots = self
            .game_slots
            .clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS)
            .min(clamped)
            .max(1);
        let seats_per_game = (clamped / eff_slots).clamp(1, MAX_SEATS_PER_GAME);
        (eff_slots, seats_per_game)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_expected_limits() {
        let cfg = NodeConfig::default();
        assert_eq!(cfg.max_seats, 32);
        assert_eq!(cfg.game_slots, 8);
        assert_eq!(cfg.listen_port, 4000);
        assert!(!cfg.auto_start);
        assert!(!cfg.headless);
        assert_eq!(cfg.effective_slots_and_seats(), (8, 4));
    }

    #[test]
    fn effective_slots_and_seats_clamps_every_boundary() {
        let cases = [
            (0, 0, (1, 8)),
            (4, 1, (1, 8)),
            (8, 64, (8, 1)),
            (32, 8, (8, 4)),
            (64, 8, (8, 8)),
            (64, 1, (1, 8)),
            (64, 64, (64, 1)),
            (200, 200, (64, 1)),
            (30, 4, (4, 7)),
            (15, 2, (2, 7)),
        ];
        for (max_seats, game_slots, expected) in cases {
            let cfg = NodeConfig { max_seats, game_slots, ..NodeConfig::default() };
            let (slots, seats) = cfg.effective_slots_and_seats();
            assert_eq!((slots, seats), expected, "max_seats={max_seats} game_slots={game_slots}");
            let clamped = max_seats.clamp(MIN_SEATS, MAX_SEATS);
            assert!((MIN_GAME_SLOTS..=MAX_GAME_SLOTS).contains(&slots));
            assert!((1..=8).contains(&seats));
            assert!(slots * seats <= clamped);
        }
    }

    #[test]
    fn host_node_settings_round_trip_and_clamping() {
        let settings = HostNodeSettings {
            region: "eu-west".into(),
            label: "home-box".into(),
            max_seats: 48,
            game_slots: 6,
            listen_port: 4123,
            auto_start: true,
            bundle_path: Some(PathBuf::from("/tmp/node.bundle")),
            extra: BTreeMap::new(),
        };
        let cfg = NodeConfig::from(&settings);
        assert_eq!(cfg.region, "eu-west");
        assert_eq!(cfg.label, "home-box");
        assert_eq!(cfg.max_seats, 48);
        assert_eq!(cfg.game_slots, 6);
        assert_eq!(cfg.listen_port, 4123);
        assert!(cfg.auto_start);
        assert_eq!(cfg.bundle_path, Some(PathBuf::from("/tmp/node.bundle")));
        assert!(!cfg.headless);
        assert_eq!(cfg.to_host_node_settings(), settings);

        let out_of_range = HostNodeSettings {
            max_seats: 1,
            game_slots: 999,
            ..HostNodeSettings::default()
        };
        let clamped_cfg = NodeConfig::from(&out_of_range);
        assert_eq!(clamped_cfg.max_seats, MIN_SEATS);
        assert_eq!(clamped_cfg.game_slots, MAX_GAME_SLOTS);
        let back = clamped_cfg.to_host_node_settings();
        assert_eq!(back.max_seats, MIN_SEATS);
        assert_eq!(back.game_slots, MAX_GAME_SLOTS);
    }

    #[test]
    fn zero_listen_port_normalizes_to_default() {
        let settings = HostNodeSettings {
            listen_port: 0,
            ..HostNodeSettings::default()
        };
        let cfg = NodeConfig::from(&settings);
        assert_eq!(cfg.listen_port, DEFAULT_LISTEN_PORT);
        assert_eq!(cfg.to_host_node_settings().listen_port, DEFAULT_LISTEN_PORT);
    }
}
