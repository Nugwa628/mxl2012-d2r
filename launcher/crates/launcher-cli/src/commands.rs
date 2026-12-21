//! One handler per command; every handler returns its JSON, human text and exit status.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use launcher_core::auth;
use launcher_core::error::{Error, Result};
use launcher_core::events::{Cancel, Event, Sink};
use launcher_core::manifest;
use launcher_core::ops::{self, Launcher};
use launcher_core::platform::platform_key;
use launcher_core::prefix_setup;
use launcher_core::types::{BackupReason, InstallMode, InstallRequest, Options, PlayMode, PrefixSetupRequest};
use serde_json::json;

use crate::args::{Cli, Command, ConfigCommand, PrefixCommand, SavesCommand, ViaArg};
use crate::render::{self, Output};

struct AuthOverrides {
    cookie_path: Option<PathBuf>,
    machine_guid: Option<String>,
    volume_serial: Option<String>,
}

pub fn execute(cli: Cli) -> Result<Output> {
    let options = Options {
        brand: cli.brand,
        data_dir: cli.data_dir,
        install_dir: cli.install_dir,
        game_dir: cli.game_dir,
        site: cli.site,
        channel: cli.channel,
        prefix: cli.prefix,
        runner: cli.runner,
        cookie_path: cli.cookie_path,
        machine_guid: cli.machine_guid,
        volume_serial: cli.volume_serial,
    };
    match cli.command {
        Command::Version => version(&options),
        Command::CheckManifest { file } => check_manifest(&options, &file),
        Command::DesktopEntry { exe, icon } => desktop_entry(&options, exe, icon),
        command => with_launcher(command, options),
    }
}

fn with_launcher(command: Command, mut options: Options) -> Result<Output> {
    let auth_overrides = AuthOverrides {
        cookie_path: options.cookie_path.clone(),
        machine_guid: options.machine_guid.clone(),
        volume_serial: options.volume_serial.clone(),
    };
    if matches!(command, Command::Config(ConfigCommand::Set { .. })) {
        // Persist these flags into settings rather than leaving them as ephemeral CLI overrides.
        options.cookie_path = None;
        options.machine_guid = None;
        options.volume_serial = None;
    }
    let mut launcher = Launcher::open(options)?;
    let sink = CliSink::default();
    let cancel = Cancel::new();
    match command {
        Command::Status { offline } => {
            let status = launcher.status(!offline)?;
            Ok(Output::new(serde_json::to_value(&status)?, render::status(&status)))
        }
        Command::Detect => {
            let detection = launcher.detect();
            Ok(Output::new(serde_json::to_value(&detection)?, render::detection(&detection)))
        }
        Command::Install { via, replace } => install(&mut launcher, InstallMode::Install, via, replace, &sink, &cancel),
        Command::Update { via } => install(&mut launcher, InstallMode::Update, via, false, &sink, &cancel),
        Command::Repair { via } => install(&mut launcher, InstallMode::Repair, via, false, &sink, &cancel),
        Command::Uninstall => {
            launcher.uninstall(&sink)?;
            Ok(Output::ok("Uninstalled; your saves were kept."))
        }
        Command::Cleanup => {
            let report = launcher.cleanup()?;
            Ok(Output::new(serde_json::to_value(&report)?, render::cleanup(&report)))
        }
        Command::CleanCache => {
            launcher.clean_cache()?;
            Ok(Output::ok("Download cache removed."))
        }
        Command::SelfUpdate => {
            let report = launcher.self_update(&sink, &cancel)?;
            Ok(Output::new(serde_json::to_value(&report)?, render::self_update(&report)))
        }
        Command::Play { dry_run, print_command, online, offline } => {
            let plan_only = dry_run || print_command;
            let mut request = launcher.play_request(plan_only)?;
            if let Some(mode) = [(online, PlayMode::Online), (offline, PlayMode::Offline)].into_iter().find_map(|(on, mode)| on.then_some(mode)) {
                request.realm = launcher.realm_for(mode)?;
            }
            let mut report = if print_command { launcher.print_command(request, &sink)? } else { launcher.play(request, &sink)? };
            if print_command {
                return Ok(Output::new(serde_json::to_value(&report.command)?, render::shell_command(&report.command)));
            }
            report.command.args = auth::redact_launch_args(&report.command.args);
            Ok(Output::new(serde_json::to_value(&report)?, render::play(&report, plan_only)))
        }
        Command::VerifyData => {
            let report = launcher.verify_data(&sink, &cancel)?;
            Ok(Output::new(serde_json::to_value(&report)?, render::verify(&report)))
        }
        Command::Saves(saves) => saves_command(&launcher, saves),
        Command::Prefix(prefix) => prefix_command(&mut launcher, prefix, &sink),
        Command::Config(config) => config_command(&mut launcher, config, auth_overrides),
        Command::Version | Command::CheckManifest { .. } | Command::DesktopEntry { .. } => {
            unreachable!("handled without a launcher")
        }
    }
}

fn install(
    launcher: &mut Launcher,
    mode: InstallMode,
    via: ViaArg,
    replace: bool,
    sink: &CliSink,
    cancel: &Cancel,
) -> Result<Output> {
    let via = via.via.unwrap_or(launcher.settings().via);
    let report = launcher.install(InstallRequest { mode, via, replace }, sink, cancel)?;
    Ok(Output::new(serde_json::to_value(&report)?, render::install(&report)))
}

fn saves_command(launcher: &Launcher, command: SavesCommand) -> Result<Output> {
    match command {
        SavesCommand::List => {
            let copies = launcher.save_copies()?;
            Ok(Output::new(serde_json::to_value(&copies)?, render::saves(&copies)))
        }
        SavesCommand::Backup => {
            let from = launcher.status(false)?.installed_version.unwrap_or_else(|| "none".to_string());
            let copy = launcher.backup_saves(BackupReason::Update { from, to: "manual".to_string() })?;
            let text = match &copy {
                Some(copy) => format!("Saves copied to {}", copy.path.display()),
                None => "There are no saves to copy.".to_string(),
            };
            Ok(Output::new(json!({ "backup": copy }), text))
        }
        SavesCommand::Restore { name } => {
            launcher.restore_save_copy(&name)?;
            Ok(Output::new(json!({ "ok": true, "restored": name }), format!("Restored {name}; the previous saves were copied first.")))
        }
    }
}

fn prefix_command(launcher: &mut Launcher, command: PrefixCommand, sink: &CliSink) -> Result<Output> {
    match command {
        PrefixCommand::Bootstrap { existing_d2r, copy_data } => {
            let request = PrefixSetupRequest { prefix: None, runner: None, existing_d2r, copy_data };
            let report = launcher.setup_prefix(request, sink)?;
            Ok(Output::new(serde_json::to_value(&report)?, render::prefix(&report)))
        }
        PrefixCommand::BattlenetInstaller { file } => {
            let pid = launcher.start_battlenet_installer(&file)?;
            Ok(Output::new(json!({ "ok": true, "pid": pid }), format!("Started the Battle.net installer (pid {pid}).")))
        }
    }
}

fn config_command(launcher: &mut Launcher, command: ConfigCommand, overrides: AuthOverrides) -> Result<Output> {
    match command {
        ConfigCommand::Show => config_output(launcher),
        ConfigCommand::Set { clear_cookie_path, clear_machine_guid, clear_volume_serial, play_mode } => {
            if overrides.cookie_path.is_some() && clear_cookie_path {
                return Err(Error::InvalidArgs("cannot combine --cookie-path with --clear-cookie-path".to_string()));
            }
            if overrides.machine_guid.is_some() && clear_machine_guid {
                return Err(Error::InvalidArgs("cannot combine --machine-guid with --clear-machine-guid".to_string()));
            }
            if overrides.volume_serial.is_some() && clear_volume_serial {
                return Err(Error::InvalidArgs("cannot combine --volume-serial with --clear-volume-serial".to_string()));
            }
            let any_change = overrides.cookie_path.is_some()
                || overrides.machine_guid.is_some()
                || overrides.volume_serial.is_some()
                || clear_cookie_path
                || clear_machine_guid
                || clear_volume_serial
                || play_mode.is_some();
            if !any_change {
                return Err(Error::InvalidArgs(
                    "specify at least one setting to update (--cookie-path, --machine-guid, --volume-serial, --play-mode, or --clear-*)"
                        .to_string(),
                ));
            }
            let mut settings = launcher.settings();
            if let Some(path) = overrides.cookie_path {
                settings.cookie_path = Some(auth::validate_cookie_path(&path)?);
            } else if clear_cookie_path {
                settings.cookie_path = None;
            }
            if let Some(guid) = overrides.machine_guid {
                settings.machine_guid = Some(auth::normalize_machine_guid(&guid)?);
            } else if clear_machine_guid {
                settings.machine_guid = None;
            }
            if let Some(serial) = overrides.volume_serial {
                settings.volume_serial = Some(auth::normalize_volume_serial(&serial)?);
            } else if clear_volume_serial {
                settings.volume_serial = None;
            }
            if play_mode.is_some() {
                settings.play_mode = play_mode;
            }
            launcher.set_settings(settings)?;
            config_output(launcher)
        }
    }
}

fn config_output(launcher: &Launcher) -> Result<Output> {
    let settings = launcher.settings();
    let summary = launcher.linux_auth_summary();
    let effective_cookie = launcher.effective_cookie_path();
    let realm = launcher.brand().realm.as_ref().map(|realm| (realm, launcher.play_mode()));
    Ok(Output::new(
        render::config_json(&settings, &summary, realm),
        render::config(&settings, &summary, effective_cookie.as_deref(), realm),
    ))
}

fn version(options: &Options) -> Result<Output> {
    let brand = ops::load_brand(options.brand.as_deref())?;
    let version = env!("CARGO_PKG_VERSION");
    Ok(Output::new(
        json!({
            "launcher_version": version,
            "launcher_name": brand.launcher_name,
            "product_id": brand.product_id,
            "display_name": brand.display_name,
            "platform": platform_key(),
        }),
        format!("{} {version} ({})", brand.launcher_name, platform_key()),
    ))
}

/// Needs neither the data lock nor an install folder.
fn check_manifest(options: &Options, file: &Path) -> Result<Output> {
    let brand = ops::load_brand(options.brand.as_deref())?;
    let bytes = std::fs::read(file).map_err(|e| Error::Manifest(format!("cannot read {}: {e}", file.display())))?;
    let report = manifest::check_manifest(&bytes, &brand)?;
    let code = if report.is_ok() { 0 } else { 1 };
    Ok(Output { json: serde_json::to_value(&report)?, text: render::manifest_check(&report), code })
}

fn desktop_entry(options: &Options, exe: Option<PathBuf>, icon: Option<PathBuf>) -> Result<Output> {
    if cfg!(windows) {
        return Err(Error::Unsupported("desktop entries are a Linux feature".to_string()));
    }
    let brand = ops::load_brand(options.brand.as_deref())?;
    let exe = match exe {
        Some(exe) => exe,
        None => std::env::current_exe()?,
    };
    let dir = applications_dir()?;
    let path = prefix_setup::write_desktop_entry_in(&brand, &exe, icon.as_deref(), &dir)?;
    Ok(Output::new(json!({ "ok": true, "path": path }), format!("Wrote {}", path.display())))
}

/// `$XDG_DATA_HOME/applications`, else `~/.local/share/applications`.
fn applications_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| Error::InvalidArgs("no user data folder to hold the desktop entry".to_string()))?;
    Ok(base.join("applications"))
}

/// Stages, warnings and log lines go to stderr; progress is shown every tenth of the work.
#[derive(Default)]
struct CliSink {
    progress: Mutex<HashMap<String, u64>>,
}

impl Sink for CliSink {
    fn emit(&self, event: Event) {
        match event {
            Event::Stage(text) => eprintln!("{text}"),
            Event::Log(text) => eprintln!("{text}"),
            Event::Warning(text) => eprintln!("warning: {text}"),
            Event::Progress { done, total, label } => {
                if total == 0 {
                    return;
                }
                let tenth = done.saturating_mul(10) / total;
                let mut last = self.progress.lock().unwrap_or_else(|p| p.into_inner());
                let key = label.split('/').next().unwrap_or_default().to_string();
                if last.get(&key).is_none_or(|seen| *seen != tenth) {
                    last.insert(key, tenth);
                    eprintln!("{}%  {label}", tenth * 10);
                }
            }
        }
    }
}
