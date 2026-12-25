mod commands;
mod work;

use std::process::ExitCode;

use clap::Parser;
use clap::error::ErrorKind;
use couch_handover::cli::usage_error;
use couch_handover::model::Error;
use couch_handover::output;
use couch_toss::cli::{Command, Options};

use commands::{allow, check, clip, hook, resolve, run, scope, setup, status, stop, turns};

fn main() -> ExitCode {
    let options = match Options::try_parse() {
        Ok(options) => options,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            print!("{error}");
            return ExitCode::SUCCESS;
        }
        Err(error) => return fail(&usage_error(&error)),
    };
    let result = match &options.command {
        Command::Setup(options) => setup(options),
        Command::Run(options) => run(options),
        Command::Scope(options) => scope(options),
        Command::Check(options) => check(options),
        Command::Resolve(options) => resolve(options),
        Command::Turns(options) => turns(options),
        Command::Status => status(),
        Command::Stop(options) => stop(options),
        Command::Allow(options) => allow(options),
        Command::Clip(command) => clip(command),
        Command::Hook => hook(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&error),
    }
}

fn print(value: &serde_json::Value) -> Result<(), Error> {
    output::write_stdout(format!("{value}\n").as_bytes())
}

fn fail(error: &Error) -> ExitCode {
    eprintln!("{error}");
    ExitCode::from(error.exit_code)
}
