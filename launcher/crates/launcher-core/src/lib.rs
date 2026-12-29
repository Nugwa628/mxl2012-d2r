//! Mod-agnostic launcher core: brand, manifest, install, update, detection and play planning.

pub mod auth;
pub mod brand;
pub mod error;
pub mod events;
pub mod game_end;
pub mod launch;
pub mod platform;
pub mod types;

pub mod channel;
pub mod manifest;
pub mod plan;
pub mod verify;

pub mod apply;
pub mod confine;
pub mod download;
pub mod http;
pub mod selfupdate;

pub mod sevenz;
pub mod zip;

pub mod datadir;
pub mod machine;
pub mod redact;
pub mod report;
pub mod saves;
pub mod send;
pub mod state;

pub mod detect;
pub mod steam;

pub mod platform_win;
pub mod play_win;

pub mod play_linux;
pub mod prefix_setup;
pub mod prefixes;
pub mod wine;

pub mod ops;
