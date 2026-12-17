//! Command-line frontend; `run` takes the full argv (program name first) and returns the exit status (spec 11.1).

mod args;
mod commands;
mod render;

use std::io::Write;

use clap::error::ErrorKind;
use clap::Parser;
use launcher_core::error::Error;

use args::Cli;

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_REFUSED: i32 = 3;
pub const EXIT_CANCELLED: i32 = 130;

/// Runs one command line against the real stdout and stderr; 0 ok, 1 failed, 2 usage, 3 refused, 130 cancelled.
pub fn run(args: &[String]) -> i32 {
    run_with(args, &mut std::io::stdout(), &mut std::io::stderr())
}

/// `run` with the output streams passed in; progress and log events still go to the process's stderr.
pub fn run_with(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let shown = error.to_string();
            return match error.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let _ = out.write_all(shown.as_bytes());
                    EXIT_OK
                }
                _ => {
                    let _ = err.write_all(shown.as_bytes());
                    EXIT_USAGE
                }
            };
        }
    };
    let json = cli.json;
    match commands::execute(cli) {
        Ok(output) => {
            let _ = out.write_all(render::output_text(&output, json).as_bytes());
            output.code
        }
        Err(error) => report_error(&error, json, out, err),
    }
}

fn report_error(error: &Error, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let code = error.exit_code();
    if json {
        let _ = writeln!(out, "{}", render::error_json(error, code));
    } else {
        let _ = writeln!(err, "error: {error}");
    }
    code
}
