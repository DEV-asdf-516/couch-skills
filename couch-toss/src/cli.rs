use clap::{Args, Parser, Subcommand};
use couch_handover::model::Error;

use crate::protocol::WorkStatus;

#[derive(Debug, Clone, Parser)]
#[command(name = "couch-toss", version, about)]
pub struct Options {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    #[command(about = "Write .couch/config.yml and record the acceptance of the terms risk")]
    Setup(SetupOptions),
    #[command(
        about = "Continue the review until the session has to act or the run ends; prints the next action as JSON or the report"
    )]
    Run(RunOptions),
    #[command(about = "List the changed paths of a run, or confirm its scope")]
    Scope(ScopeOptions),
    #[command(about = "Run one check of the confirmed scope and record its result")]
    Check(CheckOptions),
    #[command(about = "Record how the work session handled one finding")]
    Resolve(ResolveOptions),
    #[command(about = "Print one turn of a session that a rotation handed over")]
    Turns(TurnsOptions),
    #[command(about = "Print the report of the latest run")]
    Status,
    #[command(about = "Pause the open run; the next run command continues it")]
    Stop(StopOptions),
    #[command(about = "Approve one blocked path with one content hash for transfer")]
    Allow(AllowOptions),
    #[command(
        subcommand,
        about = "Take a reply from the clipboard; run by the browser agent"
    )]
    Clip(ClipCommand),
    #[command(about = "Answer a Claude Code hook event from stdin; run by the hooks of the skill")]
    Hook,
}

#[derive(Debug, Clone, Subcommand)]
pub enum ClipCommand {
    #[command(about = "Wait for the clipboard of this machine and reserve it")]
    Arm,
    #[command(about = "Store the clipboard if it holds the reply to this request")]
    Save {
        #[arg(help = "Request that the reply answers")]
        request_id: String,
    },
}

#[derive(Debug, Clone, Args)]
pub struct SetupOptions {
    #[arg(help = "Review provider: chatgpt")]
    pub provider: String,
    #[arg(
        long,
        value_name = "URL",
        requires = "project_name",
        help = "Existing ChatGPT project that receives the reviews"
    )]
    pub project_url: Option<String>,
    #[arg(
        long,
        value_name = "NAME",
        requires = "project_url",
        help = "Name of that project as ChatGPT shows it"
    )]
    pub project_name: Option<String>,
    #[arg(
        long,
        help = "Record on this machine that the user accepted the terms risk"
    )]
    pub accept_terms_risk: bool,
}

#[derive(Debug, Clone, Args)]
pub struct RunOptions {
    #[arg(help = "Review provider: chatgpt")]
    pub provider: String,
    #[arg(
        long,
        value_name = "REQUEST",
        conflicts_with = "not_sent",
        help = "The user saw this SEND_UNKNOWN request in the chat and its browser session has ended"
    )]
    pub sent: Option<String>,
    #[arg(
        long,
        value_name = "REQUEST",
        help = "The user did not find this SEND_UNKNOWN request in ChatGPT, or wants this CHAT_NOT_RECORDED request sent again in a new chat, and its browser session has ended"
    )]
    pub not_sent: Option<String>,
    #[arg(
        long,
        value_name = "URL",
        requires = "sent",
        help = "Address of the chat that holds the --sent request, when CHAT_NOT_RECORDED says its chat was not recorded"
    )]
    pub chat: Option<String>,
}

#[derive(Debug, Clone, Args)]
pub struct StopOptions {
    #[arg(
        long,
        help = "End the open or resumable run for good; the next run command starts a new run"
    )]
    pub discard: bool,
}

#[derive(Debug, Clone, Args)]
pub struct ResolveOptions {
    #[arg(help = "ID of the finding")]
    pub finding: String,
    #[arg(value_parser = work_status, help = "FIXED, DISPUTED or BLOCKED")]
    pub status: WorkStatus,
    #[arg(long, value_name = "TEXT", help = "Change, proof or obstacle")]
    pub evidence: String,
    #[arg(long, value_name = "ID", help = "Run that the finding belongs to")]
    pub run: String,
}

#[derive(Debug, Clone, Args)]
pub struct TurnsOptions {
    #[arg(help = "Number of the turn, as in omitted_turns of the continuation")]
    pub turn: u64,
    #[arg(
        long,
        value_name = "ID",
        help = "Rotation that stored the handover, as in rotation_id of the continuation"
    )]
    pub rotation: String,
    #[arg(long, help = "Print the tool calls and results of the turn too")]
    pub include_tools: bool,
}

#[derive(Debug, Clone, Args)]
pub struct ScopeOptions {
    #[arg(long, value_name = "ID", help = "Run that the scope belongs to")]
    pub run: String,
    #[arg(
        long,
        help = "Read the scope from stdin as JSON: goal, criteria, paths, checks [{name, command}] and optionally base"
    )]
    pub confirm: bool,
    #[arg(
        long,
        value_name = "COMMIT",
        conflicts_with = "confirm",
        help = "List the changes since this commit [default: merge base with the default branch]"
    )]
    pub base: Option<String>,
}

#[derive(Debug, Clone, Args)]
pub struct CheckOptions {
    #[arg(help = "Name of the check in the scope")]
    pub name: String,
    #[arg(long, value_name = "ID", help = "Run that the check belongs to")]
    pub run: String,
}

#[derive(Debug, Clone, Args)]
pub struct AllowOptions {
    #[arg(help = "Path that BLOCKED_SECRET names")]
    pub path: String,
    #[arg(help = "SHA-256 that BLOCKED_SECRET names")]
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    ChatGpt,
}

impl Provider {
    pub fn parse(name: &str) -> Result<Self, Error> {
        match name {
            "chatgpt" => Ok(Self::ChatGpt),
            "codex" => Err(Error::selection(
                "PROVIDER_NOT_IMPLEMENTED",
                "the provider codex is not implemented; only chatgpt is available",
            )),
            _ => Err(Error::usage(
                "UNKNOWN_PROVIDER",
                "the provider is unknown; only chatgpt is available",
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ChatGpt => "chatgpt",
        }
    }
}

fn work_status(name: &str) -> Result<WorkStatus, String> {
    serde_json::from_value(name.into()).map_err(|_| "use FIXED, DISPUTED or BLOCKED".to_owned())
}
