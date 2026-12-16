use std::fs;
use std::io::ErrorKind;
use std::ops::RangeInclusive;
use std::path::Path;

use couch_handover::model::Error;
use couch_handover::output::write_output;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::store;

pub const PATH: &str = ".couch/config.yml";
pub const MODEL: &str = "GPT-6.3 Astra";
pub const EFFORT: &str = "Extra High";
pub const THRESHOLD_TOKENS: u64 = 400_000;

const VERSION: u32 = 1;
const REPLY_BYTES: RangeInclusive<u64> = 1024..=10_000_000;
const WAIT_SECONDS: RangeInclusive<u64> = 1..=600;
const TRANSPORT: &str = "browser";
const PROJECT_URL: &str = r"\Ahttps://chatgpt\.com/g/g-p-[0-9A-Za-z%_-]+(/project)?/?\z";

pub const TERMS_RISK_NOT_ACCEPTED: &str = "TERMS_RISK_NOT_ACCEPTED";
const TERMS_FILE: &str = "terms.json";
const TERMS_NOTICE_VERSION: u32 = 1;
pub const TERMS_NOTICE: &str = "\
Terms risk notice
couch-toss operates ChatGPT in your browser and copies its replies automatically.
The OpenAI terms of use prohibit automatic extraction of output, so OpenAI may
limit or close the ChatGPT account that you use. You alone bear this risk.
The changes in the review scope are sent to the configured ChatGPT project.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub project_url: String,
    pub project_name: String,
    pub model: String,
    pub effort: String,
    pub transport: String,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub rotation: Rotation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub max_context_requests: u32,
    pub max_no_progress_rounds: u32,
    pub max_format_corrections: u32,
    pub max_rotations: u32,
    pub max_reply_minutes: u32,
    pub max_message_bytes: u64,
    pub max_reply_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_context_requests: 5,
            max_no_progress_rounds: 2,
            max_format_corrections: 2,
            max_rotations: 10,
            max_reply_minutes: 60,
            max_message_bytes: 10_000_000,
            max_reply_bytes: 262_144,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Rotation {
    pub warning_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub early_threshold_tokens: Option<u64>,
    pub bootstrap_budget_tokens: u64,
    pub quiet_wait_seconds: u64,
    pub ready_wait_seconds: u64,
    pub previous_exit_wait_seconds: u64,
}

impl Default for Rotation {
    fn default() -> Self {
        Self {
            warning_tokens: 350_000,
            early_threshold_tokens: None,
            bootstrap_budget_tokens: 16_000,
            quiet_wait_seconds: 60,
            ready_wait_seconds: 60,
            previous_exit_wait_seconds: 70,
        }
    }
}

impl Config {
    fn check(&self) -> Result<(), Error> {
        if self.version != VERSION {
            return Err(invalid("version must be 1"));
        }
        if self.model != MODEL {
            return Err(Error::source(
                "MODEL_NOT_ALLOWED",
                format!("{PATH}: model must be \"{MODEL}\""),
            ));
        }
        if self.effort != EFFORT {
            return Err(Error::source(
                "EFFORT_NOT_ALLOWED",
                format!("{PATH}: effort must be \"{EFFORT}\""),
            ));
        }
        if self.transport != TRANSPORT {
            return Err(invalid("transport must be \"browser\""));
        }
        let project_url = Regex::new(PROJECT_URL).expect("the pattern is valid");
        if !project_url.is_match(&self.project_url) {
            return Err(Error::source(
                "INVALID_PROJECT_URL",
                "project_url is not a ChatGPT project: https://chatgpt.com/g/g-p-<id>/project",
            ));
        }
        if self.project_name.trim().is_empty() || self.project_name.contains(char::is_control) {
            return Err(invalid("project_name must be one line of text"));
        }
        self.limits.check()?;
        self.rotation.check()
    }
}

impl Limits {
    fn check(&self) -> Result<(), Error> {
        let has_zero = self.max_no_progress_rounds == 0
            || self.max_reply_minutes == 0
            || self.max_message_bytes == 0;
        if has_zero {
            return Err(invalid(
                "limits: only max_context_requests, max_format_corrections and max_rotations may be 0",
            ));
        }
        if !REPLY_BYTES.contains(&self.max_reply_bytes) {
            return Err(invalid(
                "limits: max_reply_bytes must be between 1024 and 10000000",
            ));
        }
        Ok(())
    }
}

impl Rotation {
    fn check(&self) -> Result<(), Error> {
        let is_threshold = |tokens: u64| tokens > 0 && tokens < THRESHOLD_TOKENS;
        if !is_threshold(self.warning_tokens)
            || !self.early_threshold_tokens.is_none_or(is_threshold)
        {
            return Err(invalid(
                "rotation: warning_tokens and early_threshold_tokens must be between 1 and 399999",
            ));
        }
        if self.bootstrap_budget_tokens == 0 {
            return Err(invalid("rotation: bootstrap_budget_tokens must not be 0"));
        }
        let waits = [
            self.quiet_wait_seconds,
            self.ready_wait_seconds,
            self.previous_exit_wait_seconds,
        ];
        if !waits.iter().all(|wait| WAIT_SECONDS.contains(wait)) {
            return Err(invalid(
                "rotation: quiet_wait_seconds, ready_wait_seconds and previous_exit_wait_seconds must be between 1 and 600",
            ));
        }
        Ok(())
    }
}

pub fn load(repository: &Path) -> Result<Config, Error> {
    let text = fs::read_to_string(repository.join(PATH)).map_err(|error| match error.kind() {
        ErrorKind::NotFound => Error::source(
            "CONFIG_NOT_FOUND",
            format!("{PATH} does not exist; run setup with --project-url and --project-name"),
        ),
        _ => Error::source("CONFIG_UNREADABLE", format!("{PATH} could not be read")),
    })?;
    let config: Config =
        yaml_serde::from_str(&text).map_err(|error| invalid(&error.to_string()))?;
    config.check()?;
    Ok(config)
}

pub fn write(repository: &Path, project: Option<(&str, &str)>) -> Result<(), Error> {
    let existing = match load(repository) {
        Ok(config) => config,
        Err(error) if error.code == "CONFIG_NOT_FOUND" => {
            let Some((url, name)) = project else {
                return Err(error);
            };
            return create(repository, url, name);
        }
        Err(error) => return Err(error),
    };
    match project {
        Some((url, name)) if existing.project_url != url || existing.project_name != name => {
            Err(Error::output(
                "CONFIG_EXISTS",
                format!("{PATH} names another project; edit the file to change it"),
            ))
        }
        _ => Ok(()),
    }
}

fn create(repository: &Path, project_url: &str, project_name: &str) -> Result<(), Error> {
    let config = Config {
        version: VERSION,
        project_url: project_url.to_owned(),
        project_name: project_name.to_owned(),
        model: MODEL.to_owned(),
        effort: EFFORT.to_owned(),
        transport: TRANSPORT.to_owned(),
        limits: Limits::default(),
        rotation: Rotation::default(),
    };
    config.check()?;
    let text = yaml_serde::to_string(&config).map_err(|_| write_failed())?;
    let target = repository.join(PATH);
    if let Some(directory) = target.parent() {
        fs::create_dir_all(directory).map_err(|_| write_failed())?;
    }
    write_output(text.as_bytes(), &target, false, &[])?;
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TermsAcceptance {
    notice_version: u32,
    accepted_at: u64,
}

pub fn check_terms(machine: &Path) -> Result<(), Error> {
    let acceptance: Option<TermsAcceptance> = store::read_json(&machine.join(TERMS_FILE))?;
    if acceptance.is_some_and(|acceptance| acceptance.notice_version == TERMS_NOTICE_VERSION) {
        return Ok(());
    }
    Err(Error::selection(
        TERMS_RISK_NOT_ACCEPTED,
        "the terms risk was not accepted on this machine; run setup and read the notice",
    ))
}

pub fn accept_terms(machine: &Path) -> Result<(), Error> {
    if check_terms(machine).is_ok() {
        return Ok(());
    }
    let acceptance = TermsAcceptance {
        notice_version: TERMS_NOTICE_VERSION,
        accepted_at: store::unix_time(),
    };
    store::create_directory(machine)?;
    store::write_json(&machine.join(TERMS_FILE), &acceptance)
}

fn invalid(problem: &str) -> Error {
    Error::source("INVALID_CONFIG", format!("{PATH}: {problem}"))
}

fn write_failed() -> Error {
    Error::output("OUTPUT_FAILED", format!("{PATH} could not be written"))
}
