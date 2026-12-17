//! The clap definition of spec 11.1.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use launcher_core::types::{RunnerChoice, TransportVia};

#[derive(Parser, Debug)]
#[command(name = "d2r-mod-launcher-cli", about = "Install, update and start the mod from a terminal", disable_version_flag = true)]
pub struct Cli {
    /// Brand file (default: LAUNCHER_BRAND_FILE, brand.json beside the program, then the built-in brand)
    #[arg(long, global = true, value_name = "FILE")]
    pub brand: Option<PathBuf>,
    /// Launcher data folder (state, logs, save copies)
    #[arg(long, global = true, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,
    /// Folder the mod is installed into
    #[arg(long, global = true, value_name = "DIR")]
    pub install_dir: Option<PathBuf>,
    /// Diablo II: Resurrected folder
    #[arg(long, global = true, value_name = "DIR")]
    pub game_dir: Option<PathBuf>,
    /// Download site: an http(s) URL, a file:// URL or a folder
    #[arg(long, global = true, value_name = "URL|DIR")]
    pub site: Option<String>,
    /// Release channel
    #[arg(long, global = true, value_name = "NAME")]
    pub channel: Option<String>,
    /// Wine prefix (Linux)
    #[arg(long, global = true, value_name = "DIR")]
    pub prefix: Option<PathBuf>,
    /// Runner: umu-run, proton or wine, optionally KIND=PATH (Linux)
    #[arg(long, global = true, value_name = "KIND[=PATH]", value_parser = parse_runner)]
    pub runner: Option<RunnerChoice>,
    /// Print machine-readable JSON on stdout
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args, Debug)]
pub struct ViaArg {
    /// Transport for the files
    #[arg(long, value_name = "auto|7z|objects", value_parser = parse_via)]
    pub via: Option<TransportVia>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Show what is installed, what the channel offers and what blocks Play
    Status {
        /// Do not ask the site
        #[arg(long)]
        offline: bool,
    },
    /// List Diablo II: Resurrected folders, prefixes and runners
    Detect,
    /// Install the mod
    Install {
        #[command(flatten)]
        via: ViaArg,
        /// Take over a folder that has no install marker (unknown files are never deleted)
        #[arg(long)]
        replace: bool,
    },
    /// Update the installed mod
    Update {
        #[command(flatten)]
        via: ViaArg,
    },
    /// Check every installed file and restore the damaged ones
    Repair {
        #[command(flatten)]
        via: ViaArg,
    },
    /// Remove the installed files (saves stay)
    Uninstall,
    /// Remove the launcher's data folder except the save copies
    Cleanup,
    /// Remove downloaded archives and interrupted downloads
    CleanCache,
    /// Update this launcher from the site
    SelfUpdate,
    /// Start the game
    Play {
        /// Plan the start and print the details; start nothing
        #[arg(long, conflicts_with = "print_command")]
        dry_run: bool,
        /// Print only the command that would start the game
        #[arg(long)]
        print_command: bool,
    },
    /// Read the D2R data headless with the server (not a game run)
    VerifyData,
    /// Save copies
    #[command(subcommand)]
    Saves(SavesCommand),
    /// Wine prefix setup (Linux)
    #[command(subcommand)]
    Prefix(PrefixCommand),
    /// Write the desktop entry (Linux)
    DesktopEntry {
        /// Program to start (default: this program)
        #[arg(long, value_name = "PATH")]
        exe: Option<PathBuf>,
        #[arg(long, value_name = "PATH")]
        icon: Option<PathBuf>,
    },
    /// Show the launcher version and brand
    Version,
    /// Validate a release manifest file
    #[command(hide = true)]
    CheckManifest { file: PathBuf },
}

#[derive(Subcommand, Debug)]
pub enum SavesCommand {
    /// List the save copies
    List,
    /// Copy the current saves now
    Backup,
    /// Copy a save copy back (the current saves are copied first)
    Restore { name: String },
}

#[derive(Subcommand, Debug)]
pub enum PrefixCommand {
    /// Create the launcher's Wine prefix
    Bootstrap {
        /// Link this Diablo II: Resurrected folder into the prefix
        #[arg(long, value_name = "DIR")]
        existing_d2r: Option<PathBuf>,
        /// Copy the game data instead of linking it
        #[arg(long, requires = "existing_d2r")]
        copy_data: bool,
    },
    /// Start the Battle.net installer inside the prefix
    BattlenetInstaller { file: PathBuf },
}

fn parse_runner(text: &str) -> Result<RunnerChoice, String> {
    text.parse().map_err(|e: launcher_core::error::Error| e.to_string())
}

fn parse_via(text: &str) -> Result<TransportVia, String> {
    text.parse().map_err(|e: launcher_core::error::Error| e.to_string())
}
