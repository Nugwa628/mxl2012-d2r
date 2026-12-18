//! Windowed entry point (`--cli ...` forwards to the CLI, `--snapshot FILE` renders offscreen).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::PathBuf;

use launcher_core::error::{Error, Result};
use launcher_core::types::Options;

const USAGE: &str = "Usage: d2r-mod-launcher [--brand FILE] [--data-dir DIR] [--install-dir DIR] [--game-dir DIR]
                        [--site URL] [--channel NAME] [--prefix DIR] [--runner SPEC]
                        [--cookie-path FILE] [--machine-guid GUID] [--volume-serial HEX] [--snapshot FILE]
       d2r-mod-launcher --cli [command-line launcher arguments]";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Startup {
    Help,
    /// The command-line launcher with its full argv (program name first).
    Cli(Vec<String>),
    Gui {
        options: Box<Options>,
        snapshot: Option<PathBuf>,
    },
}

fn text(arg: &OsString) -> Result<&str> {
    arg.to_str()
        .ok_or_else(|| Error::InvalidArgs(format!("argument {arg:?} is not valid UTF-8")))
}

fn parse_args(args: &[OsString]) -> Result<Startup> {
    let program = args
        .first()
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_else(|| "d2r-mod-launcher".into());
    let rest = args.get(1..).unwrap_or_default();
    if rest.iter().any(|a| a == "--cli") {
        let mut forwarded = vec![program];
        let mut dropped = false;
        for arg in rest {
            if !dropped && arg == "--cli" {
                dropped = true;
                continue;
            }
            forwarded.push(arg.to_string_lossy().into_owned());
        }
        return Ok(Startup::Cli(forwarded));
    }

    let mut options = Options::default();
    let mut snapshot = None;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        let arg = text(arg)?;
        if arg == "--help" || arg == "-h" {
            return Ok(Startup::Help);
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(OsString::from(value))),
            _ => (arg, None),
        };
        if !matches!(
            flag,
            "--brand"
                | "--data-dir"
                | "--install-dir"
                | "--game-dir"
                | "--site"
                | "--channel"
                | "--prefix"
                | "--runner"
                | "--cookie-path"
                | "--machine-guid"
                | "--volume-serial"
                | "--snapshot"
        ) {
            return Err(Error::InvalidArgs(format!("unknown argument '{arg}'")));
        }
        let value = match inline.or_else(|| iter.next().cloned()) {
            Some(value) if !value.is_empty() => value,
            _ => return Err(Error::InvalidArgs(format!("{flag} needs a value"))),
        };
        let path = || PathBuf::from(&value);
        match flag {
            "--brand" => options.brand = Some(path()),
            "--data-dir" => options.data_dir = Some(path()),
            "--install-dir" => options.install_dir = Some(path()),
            "--game-dir" => options.game_dir = Some(path()),
            "--prefix" => options.prefix = Some(path()),
            "--cookie-path" => options.cookie_path = Some(path()),
            "--snapshot" => snapshot = Some(path()),
            "--site" => options.site = Some(text(&value)?.to_owned()),
            "--channel" => options.channel = Some(text(&value)?.to_owned()),
            "--runner" => options.runner = Some(text(&value)?.parse()?),
            "--machine-guid" => options.machine_guid = Some(text(&value)?.to_owned()),
            "--volume-serial" => options.volume_serial = Some(text(&value)?.to_owned()),
            _ => unreachable!("flag list checked above"),
        }
    }
    Ok(Startup::Gui {
        options: Box::new(options),
        snapshot,
    })
}

/// Report a start-up failure; a window with the text unless the run is scripted.
fn fail(err: &Error, dialog: bool) -> ! {
    eprintln!("d2r-mod-launcher: {err}");
    if dialog {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("d2r-mod-launcher")
            .set_description(err.to_string())
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
    std::process::exit(err.exit_code());
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    let (options, snapshot) = match parse_args(&args) {
        Ok(Startup::Cli(forwarded)) => {
            launcher_core::platform_win::attach_parent_console();
            std::process::exit(launcher_cli::run(&forwarded));
        }
        Ok(Startup::Help) => {
            launcher_core::platform_win::attach_parent_console();
            println!("{USAGE}");
            return;
        }
        Ok(Startup::Gui { options, snapshot }) => (*options, snapshot),
        Err(err) => {
            launcher_core::platform_win::attach_parent_console();
            eprintln!("{USAGE}");
            fail(&err, false);
        }
    };

    let scripted = snapshot.is_some();
    let mut app = match launcher_gui::app::make_app(options) {
        Ok(app) => app,
        Err(err) => fail(&err, !scripted),
    };
    if let Some(path) = snapshot {
        match launcher_gui::snapshot::render_snapshot(app.as_mut(), &path) {
            Ok(()) => return,
            Err(err) => fail(&err, false),
        }
    }
    if let Err(err) = launcher_gui::host::run(app) {
        // The host has already shown its own message for window and graphics failures.
        eprintln!("d2r-mod-launcher: {err}");
        std::process::exit(err.exit_code());
    }
}

#[cfg(test)]
mod tests {
    use launcher_core::types::{RunnerChoice, RunnerKind};

    use super::*;

    fn parse(args: &[&str]) -> Result<Startup> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        parse_args(&args)
    }

    #[test]
    fn no_arguments_start_the_window_with_default_options() {
        assert_eq!(
            parse(&["d2r-mod-launcher"]).unwrap(),
            Startup::Gui {
                options: Box::new(Options::default()),
                snapshot: None
            }
        );
    }

    #[test]
    fn cli_forwards_everything_else_with_the_program_name() {
        assert_eq!(
            parse(&["launcher", "--cli", "status", "--json"]).unwrap(),
            Startup::Cli(vec!["launcher".into(), "status".into(), "--json".into()])
        );
        assert_eq!(
            parse(&["launcher", "--brand", "b.json", "--cli", "play"]).unwrap(),
            Startup::Cli(vec![
                "launcher".into(),
                "--brand".into(),
                "b.json".into(),
                "play".into()
            ])
        );
    }

    #[test]
    fn only_the_first_cli_token_is_dropped() {
        assert_eq!(
            parse(&["l", "--cli", "--cli"]).unwrap(),
            Startup::Cli(vec!["l".into(), "--cli".into()])
        );
    }

    #[test]
    fn every_option_is_read_in_both_spellings() {
        let startup = parse(&[
            "l",
            "--brand",
            "b.json",
            "--data-dir=/data",
            "--install-dir",
            "/inst",
            "--game-dir=/game",
            "--site",
            "https://site.invalid/",
            "--channel=test",
            "--prefix",
            "/pfx",
            "--runner=wine=/opt/wine",
            "--cookie-path",
            "/opt/pfx/cookie.bin",
            "--machine-guid=00112233-4455-6677-8899-aabbccddeeff",
            "--volume-serial",
            "1234-5678",
            "--snapshot",
            "out.png",
        ])
        .unwrap();
        let Startup::Gui { options, snapshot } = startup else {
            panic!("not a window start")
        };
        assert_eq!(options.brand, Some(PathBuf::from("b.json")));
        assert_eq!(options.data_dir, Some(PathBuf::from("/data")));
        assert_eq!(options.install_dir, Some(PathBuf::from("/inst")));
        assert_eq!(options.game_dir, Some(PathBuf::from("/game")));
        assert_eq!(options.site.as_deref(), Some("https://site.invalid/"));
        assert_eq!(options.channel.as_deref(), Some("test"));
        assert_eq!(options.prefix, Some(PathBuf::from("/pfx")));
        assert_eq!(
            options.runner,
            Some(RunnerChoice::Explicit {
                kind: RunnerKind::Wine,
                path: PathBuf::from("/opt/wine")
            })
        );
        assert_eq!(
            options.cookie_path,
            Some(PathBuf::from("/opt/pfx/cookie.bin"))
        );
        assert_eq!(
            options.machine_guid.as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(options.volume_serial.as_deref(), Some("1234-5678"));
        assert_eq!(snapshot, Some(PathBuf::from("out.png")));
    }

    #[test]
    fn linux_auth_flags_accept_both_spellings() {
        let Startup::Gui { options, .. } = parse(&[
            "l",
            "--cookie-path=/opt/alt/cookie.bin",
            "--machine-guid",
            "{a1B2c3D4-e5F6-7890-aBcD-Ef0123456789}",
            "--volume-serial=0xDEADBEEF",
        ])
        .unwrap() else {
            panic!("not a window start")
        };
        assert_eq!(
            options.cookie_path,
            Some(PathBuf::from("/opt/alt/cookie.bin"))
        );
        assert_eq!(
            options.machine_guid.as_deref(),
            Some("{a1B2c3D4-e5F6-7890-aBcD-Ef0123456789}")
        );
        assert_eq!(options.volume_serial.as_deref(), Some("0xDEADBEEF"));
    }

    #[test]
    fn bad_input_is_a_usage_error() {
        for args in [
            &["l", "--bogus"][..],
            &["l", "--site"],
            &["l", "--channel="],
            &["l", "--cookie-path"],
            &["l", "--cookie-path="],
            &["l", "--machine-guid"],
            &["l", "--machine-guid="],
            &["l", "--volume-serial"],
            &["l", "--volume-serial="],
            &["l", "stray"],
            &["l", "--runner", "nope"],
        ] {
            let err = parse(args).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{args:?}: {err}");
        }
    }

    #[test]
    fn help_is_recognized() {
        assert_eq!(parse(&["l", "--help"]).unwrap(), Startup::Help);
        assert_eq!(parse(&["l", "-h"]).unwrap(), Startup::Help);
    }
}
