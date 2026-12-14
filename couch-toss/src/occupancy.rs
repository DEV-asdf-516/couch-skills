use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{PATH, Rotation, THRESHOLD_TOKENS};
use crate::store;

const DEFAULT_WINDOW: u64 = 400_000;
const LARGE_CONTEXT: u64 = 1_000_000;
const HELD_CONTEXT: u64 = 200_000;
const SMALLEST_WINDOW: u64 = 100_000;
const RESERVED_TOKENS: u64 = 33_000;

const WINDOW_VARIABLE: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
const PERCENT_VARIABLE: &str = "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE";
const HELD_VARIABLE: &str = "CLAUDE_CODE_DISABLE_1M_CONTEXT";
const WINDOW_KEY: &str = "autoCompactWindow";
const SETTINGS_FILE: &str = "settings.json";

#[cfg(target_os = "macos")]
const MANAGED_DIRECTORY: &str = "/Library/Application Support/ClaudeCode";
#[cfg(not(target_os = "macos"))]
const MANAGED_DIRECTORY: &str = "/etc/claude-code";
const MANAGED_PROFILE: &str = "/Library/Managed Preferences/com.anthropic.claudecode.plist";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub session: String,
    pub model: Option<String>,
    pub observed_at: u64,
    pub source: Source,
    pub validity: Validity,
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Source {
    Transcript,
    EventStream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Validity {
    Observed,
    Unobserved,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warning,
    Rotate { overshoot: u64 },
}

pub fn observe<'a>(
    session: &str,
    source: Source,
    records: impl IntoIterator<Item = &'a Map<String, Value>>,
) -> Observation {
    let mut observation = Observation {
        session: session.to_owned(),
        model: None,
        observed_at: store::unix_time(),
        source,
        validity: Validity::Unobserved,
        tokens: None,
    };
    let mut has_reply = false;
    for record in records {
        let is_subagent = record.get("isSidechain") == Some(&Value::Bool(true))
            || record
                .get("parent_tool_use_id")
                .is_some_and(|parent| !parent.is_null());
        if is_subagent {
            continue;
        }
        let name = |key: &str| record.get(key).and_then(Value::as_str);
        if name("type") == Some("system") && name("subtype") == Some("compact_boundary") {
            has_reply = false;
            observation.validity = Validity::Unobserved;
            observation.tokens = None;
        }
        let Some(message) = record
            .get("message")
            .filter(|_| name("type") == Some("assistant"))
        else {
            continue;
        };
        let model = message["model"].as_str();
        if model == Some("<synthetic>") {
            continue;
        }
        observation.model = model.map(str::to_owned);
        observation.tokens = occupied_tokens(&message["usage"]);
        observation.validity = match observation.tokens {
            Some(_) => Validity::Observed,
            None if has_reply => Validity::Lost,
            None => Validity::Unobserved,
        };
        has_reply = true;
    }
    observation
}

fn occupied_tokens(usage: &Value) -> Option<u64> {
    let parts = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "output_tokens",
    ];
    let tokens: Option<u64> = parts.iter().map(|name| usage[*name].as_u64()).sum();
    tokens.filter(|tokens| *tokens > 0)
}

impl Observation {
    pub fn level(&self, rotation: &Rotation) -> Result<Level, Error> {
        if self.validity == Validity::Lost {
            return Err(blocked(
                "the latest reply of the session has no token usage, so its context is not known",
            ));
        }
        let Some(tokens) = self.tokens else {
            return Ok(Level::Normal);
        };
        let threshold = rotation.early_threshold_tokens.unwrap_or(THRESHOLD_TOKENS);
        Ok(match tokens.checked_sub(threshold) {
            Some(overshoot) => Level::Rotate { overshoot },
            None if tokens >= rotation.warning_tokens => Level::Warning,
            None => Level::Normal,
        })
    }
}

pub fn blocked(problem: &str) -> Error {
    Error::source("BLOCKED_CONTEXT_GUARD", problem)
}

pub fn check_window(
    model: Option<&str>,
    repository: &Path,
    rotation: &Rotation,
) -> Result<(), Error> {
    if rotation.early_threshold_tokens.is_some() {
        return Ok(());
    }
    let window = model.and_then(|model| compaction_window(model, repository));
    let compacts_at = window.and_then(compaction_start);
    if compacts_at.is_some_and(|tokens| tokens > THRESHOLD_TOKENS) {
        return Ok(());
    }
    let window = window.map_or("not known".to_owned(), |window| format!("{window} tokens"));
    let model = model.unwrap_or("an unknown model");
    Err(Error::source(
        "THRESHOLD_UNREACHABLE",
        format!(
            "the auto-compaction window of {model} is {window}, so compaction can run before {THRESHOLD_TOKENS} tokens; set {WINDOW_KEY} for this model to 1000000 (/autocompact 1M), or set rotation.early_threshold_tokens in {PATH}"
        ),
    ))
}

pub fn compaction_window(model: &str, repository: &Path) -> Option<u64> {
    let context = context_window(model)?;
    let window = match env::var_os(WINDOW_VARIABLE) {
        Some(value) => parse_window(&value)?.max(SMALLEST_WINDOW),
        None => saved_window(model, repository)?,
    };
    Some(window.min(context))
}

fn compaction_start(window: u64) -> Option<u64> {
    let start = window.saturating_sub(RESERVED_TOKENS);
    let Some(percent) = env::var_os(PERCENT_VARIABLE) else {
        return Some(start);
    };
    let percent: u64 = percent.to_str()?.trim().parse().ok()?;
    let is_percent = (1..=100).contains(&percent);
    is_percent.then(|| start.min(window * percent / 100))
}

fn context_window(model: &str) -> Option<u64> {
    let is_held = env::var_os(HELD_VARIABLE)
        .is_some_and(|value| !value.is_empty() && value != "0" && value != "false");
    if is_held {
        return Some(HELD_CONTEXT);
    }
    let (family, version) = canonical(model)?;
    let has_large_context = match family {
        "fable" => true,
        "opus" => version >= vec![4, 7],
        "sonnet" => version >= vec![5],
        "haiku" => version == [5, 5],
        _ => false,
    };
    (has_large_context || model.to_ascii_lowercase().contains("[1m]")).then_some(LARGE_CONTEXT)
}

fn canonical(model: &str) -> Option<(&str, Vec<u32>)> {
    let (_, name) = model.split_once("claude-")?;
    let mut parts = name.split(|c: char| !c.is_ascii_alphanumeric());
    let family = parts.next()?;
    let version = parts
        .take_while(|part| part.len() <= 2)
        .map_while(|part| part.parse().ok());
    Some((family, version.collect()))
}

fn parse_window(value: &OsString) -> Option<u64> {
    let value = value.to_str()?.trim().to_ascii_lowercase();
    let (number, unit) = match value.strip_suffix(['k', 'm']) {
        Some(number) if value.ends_with('k') => (number, 1_000),
        Some(number) => (number, 1_000_000),
        None => (value.as_str(), 1),
    };
    number.parse::<u64>().ok()?.checked_mul(unit)
}

fn saved_window(model: &str, repository: &Path) -> Option<u64> {
    if Path::new(MANAGED_PROFILE).exists() {
        return None;
    }
    let project = repository.join(".claude");
    let user = match env::var_os("CLAUDE_CONFIG_DIR") {
        Some(directory) => PathBuf::from(directory),
        None => env::home_dir()?.join(".claude"),
    };
    let scopes = [
        managed_files()?,
        vec![project.join("settings.local.json")],
        vec![project.join(SETTINGS_FILE)],
        vec![user.join(SETTINGS_FILE)],
    ];
    for files in scopes {
        let mut documents = Vec::new();
        for file in files {
            match fs::read(&file) {
                Ok(bytes) => documents.push(serde_json::from_slice::<Map<_, _>>(&bytes).ok()?),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(_) => return None,
            }
        }
        let of_model = documents
            .iter()
            .find_map(|document| model_window(document, model));
        let of_all = || {
            documents
                .iter()
                .find_map(|document| document.get(WINDOW_KEY))
        };
        if let Some(value) = of_model.or_else(of_all) {
            return match value.as_str() {
                Some("auto") => Some(DEFAULT_WINDOW),
                _ => value.as_u64().filter(|window| *window >= SMALLEST_WINDOW),
            };
        }
    }
    Some(DEFAULT_WINDOW)
}

fn managed_files() -> Option<Vec<PathBuf>> {
    let directory = Path::new(MANAGED_DIRECTORY);
    let mut files = Vec::new();
    match fs::read_dir(directory.join("managed-settings.d")) {
        Ok(entries) => {
            for entry in entries {
                let path = entry.ok()?.path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    files.push(path);
                }
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    files.sort();
    files.reverse();
    files.push(directory.join("managed-settings.json"));
    Some(files)
}

fn model_window<'a>(document: &'a Map<String, Value>, model: &str) -> Option<&'a Value> {
    let models = document.get("modelSettings")?.as_object()?;
    let known = canonical(model);
    models
        .iter()
        .filter(|(name, _)| canonical(name) == known)
        .find_map(|(_, settings)| settings.get(WINDOW_KEY))
}
