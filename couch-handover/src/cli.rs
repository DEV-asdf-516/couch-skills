use std::path::PathBuf;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::adapters::antigravity::StorageRoot;
use crate::encode::Format;
use crate::model::Error;
use crate::tokens::Tokenizer;

#[derive(Debug, Clone, Parser)]
#[command(
    name = "couch-handover",
    version,
    about,
    args_conflicts_with_subcommands = true
)]
pub struct Options {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[arg(long, value_enum, help = "Provider that wrote the transcript")]
    pub provider: Option<Provider>,
    #[arg(
        long,
        value_name = "ID",
        conflicts_with_all = ["input", "latest", "hook_stdin"],
        help = "Session to find and export"
    )]
    pub session: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with_all = ["latest", "hook_stdin"],
        help = "Transcript file to export"
    )]
    pub input: Option<PathBuf>,
    #[arg(
        long,
        conflicts_with = "hook_stdin",
        help = "Export the session of --provider with the newest record"
    )]
    pub latest: bool,
    #[arg(long, help = "Export the session that a hook object on stdin names")]
    pub hook_stdin: bool,
    #[arg(
        long,
        value_name = "DIR",
        help = "With --session or --latest: first recorded working directory"
    )]
    pub cwd: Option<PathBuf>,
    #[arg(
        long,
        value_enum,
        help = "With --session or --latest: Antigravity storage"
    )]
    pub host: Option<StorageRoot>,
    #[arg(
        long,
        value_name = "UUID",
        help = "Claude leaf row that selects a branch"
    )]
    pub branch: Option<String>,
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u64).range(1..),
        conflicts_with_all = ["from_turn", "to_turn"],
        help = "Export only the last N user turns"
    )]
    pub last: Option<u64>,
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "First user turn to export, counted from 1"
    )]
    pub from_turn: Option<u64>,
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Last user turn to export, inclusive"
    )]
    pub to_turn: Option<u64>,
    #[arg(long, help = "Export tool calls, inputs and results")]
    pub include_tools: bool,
    #[arg(
        long,
        help = "Export the subagent sessions that the exported turns started"
    )]
    pub include_agents: bool,
    #[arg(
        long,
        conflicts_with_all = ["last", "from_turn", "to_turn"],
        help = "Export the recorded sessions that this session continues"
    )]
    pub include_ancestors: bool,
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with_all = ["stdout", "copy"],
        help = "Write the document to this file [default: ./handover.toon, .json or .txt (hybrid), by format]; with --split-tokens: to this directory [default: ./handover]"
    )]
    pub output: Option<PathBuf>,
    #[arg(
        long,
        conflicts_with = "copy",
        help = "Write the document to stdout instead of a file"
    )]
    pub stdout: bool,
    #[arg(long, help = "Copy the document to the clipboard instead of a file")]
    pub copy: bool,
    #[arg(
        long,
        conflicts_with_all = ["stdout", "copy"],
        help = "Replace an existing output file, or directory of parts, that differs"
    )]
    pub force: bool,
    #[arg(long, value_enum, default_value_t, help = "Output format")]
    pub format: Format,
    #[arg(
        long,
        value_enum,
        help = "With --format auto: tokenizer that counts the tokens [default: o200k_base]"
    )]
    pub tokenizer: Option<Tokenizer>,
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u64).range(1..),
        conflicts_with_all = ["stdout", "copy", "max_bytes"],
        help = "With --format auto: write a directory of parts with at most N tokens each"
    )]
    pub split_tokens: Option<u64>,
    #[arg(
        long,
        value_name = "BYTES",
        help = "Fail when the document is larger; nothing is cut"
    )]
    pub max_bytes: Option<u64>,
    #[arg(long, help = "Drop an incomplete last line and record it")]
    pub allow_partial: bool,
    #[arg(long, help = "Exclude unknown types and record them")]
    pub allow_unknown: bool,
    #[arg(
        long,
        value_name = "FILE",
        help = "JSON file with additional redaction rules"
    )]
    pub redact_rules: Option<PathBuf>,
    #[arg(long, help = "Do not mask credentials")]
    pub no_redact: bool,
}

impl Options {
    pub fn check(&self) -> Result<(), Error> {
        let range = self.from_turn.zip(self.to_turn);
        if range.is_some_and(|(from, to)| from > to) {
            return Err(Error::usage(
                "USAGE",
                "--from-turn is greater than --to-turn; see --help",
            ));
        }
        if self.latest && self.provider.is_none() {
            return Err(Error::usage(
                "USAGE",
                "--latest needs --provider; see --help",
            ));
        }
        if self.tokenizer.is_some() && self.format != Format::Auto {
            return Err(Error::usage(
                "USAGE",
                "--tokenizer works only with --format auto; see --help",
            ));
        }
        if self.split_tokens.is_some() && self.format != Format::Auto {
            return Err(Error::usage(
                "USAGE",
                "--split-tokens works only with --format auto; see --help",
            ));
        }
        check_host(self.host, self.provider)?;
        let filters_sessions = self.cwd.is_some() || self.host.is_some();
        if filters_sessions && self.session.is_none() && !self.latest {
            return Err(Error::usage(
                "USAGE",
                "--cwd and --host work only with --session or --latest; see --help",
            ));
        }
        if self.branch.is_some() && self.provider() != Some(Provider::Claude) {
            return Err(Error::usage(
                "USAGE",
                "--branch works only with --provider claude; see --help",
            ));
        }
        Ok(())
    }

    pub fn provider(&self) -> Option<Provider> {
        let of_host = self.host.map(|_| Provider::Antigravity);
        let of_branch = self.branch.as_ref().map(|_| Provider::Claude);
        self.provider.or(of_host).or(of_branch)
    }
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    #[command(about = "List sessions, the newest record first")]
    List(ListOptions),
}

#[derive(Debug, Clone, Args)]
pub struct ListOptions {
    #[arg(long, value_enum, help = "List only sessions of this provider")]
    pub provider: Option<Provider>,
    #[arg(
        long,
        value_name = "DIR",
        help = "List only sessions with this first recorded working directory"
    )]
    pub cwd: Option<PathBuf>,
    #[arg(long, value_enum, help = "List only this Antigravity storage")]
    pub host: Option<StorageRoot>,
    #[arg(long, value_enum, default_value_t, help = "Output format")]
    pub format: ListFormat,
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u64).range(1..),
        conflicts_with = "all",
        help = "List only the N newest sessions (text default: 20, json default: all)"
    )]
    pub limit: Option<u64>,
    #[arg(long, help = "List every session in text output")]
    pub all: bool,
}

impl ListOptions {
    pub fn check(&self) -> Result<(), Error> {
        check_host(self.host, self.provider)
    }

    pub fn provider(&self) -> Option<Provider> {
        let of_host = self.host.map(|_| Provider::Antigravity);
        self.provider.or(of_host)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum ListFormat {
    #[default]
    Text,
    Json,
}

fn check_host(host: Option<StorageRoot>, provider: Option<Provider>) -> Result<(), Error> {
    if host.is_some() && provider.is_some_and(|provider| provider != Provider::Antigravity) {
        return Err(Error::usage(
            "USAGE",
            "--host works only with --provider antigravity; see --help",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Provider {
    Claude,
    Codex,
    Antigravity,
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Antigravity];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }
}

pub fn usage_error(error: &clap::Error) -> Error {
    let problem = match error.kind() {
        ErrorKind::UnknownArgument | ErrorKind::InvalidSubcommand => "unknown argument",
        ErrorKind::MissingRequiredArgument => "missing required option",
        ErrorKind::ArgumentConflict => "options cannot be combined",
        ErrorKind::InvalidValue | ErrorKind::ValueValidation | ErrorKind::NoEquals => {
            "invalid option value"
        }
        _ => "invalid arguments",
    };
    let names = match error.get(ContextKind::InvalidArg) {
        _ if error.kind() == ErrorKind::UnknownArgument => String::new(),
        Some(ContextValue::String(name)) => format!(" {name}"),
        Some(ContextValue::Strings(names)) => format!(" {}", names.join(", ")),
        _ => String::new(),
    };
    Error::usage("USAGE", format!("{problem}{names}; see --help"))
}
