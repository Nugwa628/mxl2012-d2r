#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;

use clap::Parser;
use node_host::cli::{should_attach_console, CliArgs};

fn attach_parent_console() {
    #[cfg(windows)]
    {
        // SAFETY: failure when no parent console exists is expected and ignored.
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
    }
}

fn main() {
    let raw_args: Vec<OsString> = std::env::args_os().collect();
    if should_attach_console(&raw_args) {
        attach_parent_console();
    }

    let cli = match CliArgs::try_parse_from(&raw_args) {
        Ok(cli) => cli,
        Err(err) => {
            attach_parent_console();
            let _ = err.print();
            std::process::exit(err.exit_code());
        }
    };

    if let Err(msg) = cli.validate() {
        attach_parent_console();
        eprintln!("node-host: {msg}");
        std::process::exit(2);
    }

    if cli.headless {
        std::process::exit(node_host::headless::run(&cli));
    }

    if let Err(err) = node_host::gui::run_gui(&cli) {
        eprintln!("node-host: {err}");
        std::process::exit(1);
    }
}
