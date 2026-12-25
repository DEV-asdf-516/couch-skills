use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::super::is_identifier;

const FULL_TRANSCRIPT: &str = "transcript_full.jsonl";
const CUT_TRANSCRIPT: &str = "transcript.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum StorageRoot {
    Cli,
    App,
    Ide,
}

impl StorageRoot {
    pub const ALL: [Self; 3] = [Self::Cli, Self::App, Self::Ide];

    pub fn directory(self) -> &'static str {
        match self {
            Self::Cli => ".gemini/antigravity-cli",
            Self::App => ".gemini/antigravity",
            Self::Ide => ".gemini/antigravity-ide",
        }
    }

    pub fn source_host(self) -> Option<&'static str> {
        match self {
            Self::Cli => Some("cli"),
            Self::App => None,
            Self::Ide => Some("ide"),
        }
    }
}

#[derive(Debug)]
pub struct Location {
    pub root: Option<StorageRoot>,
    pub conversation_id: Option<String>,
    pub(super) role: &'static str,
}

impl Location {
    pub fn of(path: &Path) -> Self {
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let root = env::home_dir().and_then(|home| {
            StorageRoot::ALL.into_iter().find(|root| {
                let directory = fs::canonicalize(home.join(root.directory()));
                directory.is_ok_and(|directory| path.starts_with(directory))
            })
        });

        let mut names = path.iter().rev().map(|name| name.to_str());
        let role = match names.next().flatten() {
            Some(FULL_TRANSCRIPT) => "transcript-full",
            _ => "transcript",
        };
        let is_log = names.next().flatten() == Some("logs")
            && names.next().flatten() == Some(".system_generated");
        let conversation_id = names.next().flatten();
        let is_in_brain = names.next().flatten() == Some("brain");
        Self {
            root,
            conversation_id: conversation_id
                .filter(|id| is_log && is_in_brain && is_identifier(id))
                .map(str::to_owned),
            role,
        }
    }

    pub fn source_host(&self) -> Option<&'static str> {
        self.root.and_then(StorageRoot::source_host)
    }
}

pub fn transcripts_of(conversation: &Path) -> Vec<PathBuf> {
    let logs = conversation.join(".system_generated/logs");
    let files = [FULL_TRANSCRIPT, CUT_TRANSCRIPT].map(|name| logs.join(name));
    files.into_iter().filter(|file| file.is_file()).collect()
}

pub fn stored_conversations(root: &Path) -> Vec<String> {
    let entries = fs::read_dir(root.join("conversations"));
    let names = entries
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name());
    names
        .filter_map(|name| {
            let name = name.to_str()?;
            let id = name.strip_suffix(".db").or(name.strip_suffix(".pb"))?;
            Some(id.to_owned())
        })
        .collect()
}

pub fn cached_conversations(root: &Path) -> Vec<(String, String)> {
    let bytes = fs::read(root.join("cache/last_conversations.json")).unwrap_or_default();
    let cached: Map<String, Value> = serde_json::from_slice(&bytes).unwrap_or_default();
    cached
        .into_iter()
        .filter_map(|(workspace, id)| {
            let id = id.as_str().filter(|id| is_identifier(id))?;
            Some((workspace, id.to_owned()))
        })
        .collect()
}
