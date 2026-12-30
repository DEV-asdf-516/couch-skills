use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use couch_handover::model::Error;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::continuation;
use crate::session::end_session;
use crate::store::{
    self, Ready, Rotation, SessionRecord, StoppedTurn, Store, WORKFLOW_FILE, WorkflowRecord,
};

pub const ROTATION_NOTICE: &str = "couch-toss moves this work to a new session";
pub const TIME_TO_HOLD: Duration = Duration::from_secs(10 * 60);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

const READ_ONLY_TOOLS: [&str; 3] = ["Read", "Grep", "Glob"];
const PROGRAM: &str = "couch-toss";
const COMMANDS_DURING_ROTATION: [&str; 3] = ["run", "status", "stop"];

#[derive(Debug, Deserialize)]
pub struct Input {
    session_id: String,
    cwd: String,
    hook_event_name: String,
    transcript_path: String,
    permission_mode: Option<String>,
    effort: Option<Effort>,
    tool_name: Option<String>,
    #[serde(default)]
    tool_input: Value,
    tool_use_id: Option<String>,
    background_tasks: Option<Vec<BackgroundTask>>,
}

#[derive(Debug, Deserialize)]
struct Effort {
    level: String,
}

#[derive(Debug, Deserialize)]
struct BackgroundTask {
    command: Option<String>,
}

pub fn decide(input: &Input) -> Result<Option<Value>, Error> {
    let store = match Store::open(Path::new(&input.cwd)) {
        Err(error) if error.code == "NOT_A_WORKTREE" => return Ok(None),
        store => store?,
    };
    let is_listed = matches!(store.find(&input.session_id), Ok(Some(_)));
    let is_registered = store.has_session(&input.session_id) || is_listed;
    match input.hook_event_name.as_str() {
        "Stop" if is_registered => {
            input.record_stop(&store)?;
            Ok(None)
        }
        "SessionStart" if is_registered => match input.hold(&store) {
            Ok(()) => Ok(None),
            Err(error) => Ok(Some(
                json!({"continue": false, "stopReason": error.to_string()}),
            )),
        },
        "PreToolUse" if is_registered || input.is_couch_toss() => {
            let reason = match input.reason_to_deny(&store) {
                Err(error) if is_registered => Some(format!(
                    "couch-toss cannot read its state, so this session may not work: {error}"
                )),
                reason => reason?,
            };
            Ok(reason.map(|reason| {
                json!({"hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }})
            }))
        }
        _ => Ok(None),
    }
}

impl Input {
    fn hold(&self, store: &Store) -> Result<(), Error> {
        let _ = self.record_ready(store);
        let started = Instant::now();
        let may_start = loop {
            match self.may_start(store).unwrap_or(None) {
                Some(may_start) => break may_start,
                None if started.elapsed() >= TIME_TO_HOLD => break false,
                None => sleep(POLL_INTERVAL),
            }
        };
        let stopping = Instant::now();
        while !may_start && end_session(&self.session_id)? {
            if stopping.elapsed() >= Duration::from_secs(10) {
                return Err(crate::session::still_running(&self.session_id));
            }
            sleep(POLL_INTERVAL);
        }
        Ok(())
    }

    fn record_ready(&self, store: &Store) -> Result<(), Error> {
        let Some(workflow) = store.find(&self.session_id)? else {
            return Ok(());
        };
        let Some(rotation) = workflow.rotation_to(&self.session_id)? else {
            return Ok(());
        };
        store.change_session(&self.session_id, |record| {
            record.map(|record| SessionRecord {
                transcript: self.transcript_path.clone(),
                ..record
            })
        })?;
        if workflow.owner()?.active_session == self.session_id {
            return Ok(());
        }
        let checked = continuation::verify(&workflow, &rotation, store.root());
        let ready = Ready {
            session: self.session_id.clone(),
            problem: checked.err().map(|error| error.to_string()),
        };
        let file = rotation.ready_file(&self.session_id);
        workflow.write(&file, rotation.source_generation, 0, ready)?;
        Ok(())
    }

    fn may_start(&self, store: &Store) -> Result<Option<bool>, Error> {
        let Some(workflow) = store.find(&self.session_id)? else {
            return Ok(None);
        };
        let rotations = workflow.rotations()?;
        if workflow.owner()?.active_session == self.session_id {
            let is_pending = workflow.pending_rotation()?.is_some();
            return Ok((!is_pending).then_some(true));
        }
        let is_successor =
            |rotation: &&Rotation| rotation.successor.as_deref() == Some(&self.session_id);
        if let Some(last) = rotations.last().filter(is_successor)
            && !last.is_over()
        {
            return Ok(None);
        }
        let mut transferred = rotations.iter().filter(|one| one.is_transferred());
        let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let is_root = record.is_some_and(|record| record.value.root_session == self.session_id);
        Ok(Some(is_root || transferred.any(|one| is_successor(&one))))
    }

    fn reason_to_deny(&self, store: &Store) -> Result<Option<String>, Error> {
        let is_couch_toss = self.is_couch_toss();
        let workflow = store.find(&self.session_id)?;
        let owner = workflow
            .as_ref()
            .map(|workflow| workflow.owner())
            .transpose()?;
        let generation = owner
            .as_ref()
            .filter(|owner| owner.active_session == self.session_id)
            .map(|owner| owner.generation);
        let record = match is_couch_toss {
            true => self.record_call(store, workflow.is_some(), generation)?,
            false => self.record_work(store)?,
        };

        let (Some(workflow), Some(owner)) = (workflow, owner) else {
            let was_bound = record.is_some_and(|record| record.generation.is_some());
            if !was_bound || is_couch_toss || store.is_listed(&self.session_id)? {
                return Ok(None);
            }
            return Ok(Some(
                "the workflow of this session is missing, so this session may only call couch-toss"
                    .to_owned(),
            ));
        };
        let run = workflow.latest_run()?;
        if run.is_none_or(|run| run.value.outcome.is_some()) {
            return Ok(None);
        }
        if record.is_none() && !is_couch_toss {
            return Ok(Some(
                "the session record of this session is missing, so this session may only call couch-toss"
                    .to_owned(),
            ));
        }
        let is_stale = record
            .and_then(|record| record.generation)
            .is_some_and(|known| known != owner.generation);
        if generation.is_none() || is_stale {
            let is_read_only = self
                .tool_name
                .as_deref()
                .is_some_and(|tool| READ_ONLY_TOOLS.contains(&tool));
            return Ok((!is_read_only && !is_couch_toss).then(|| {
                format!(
                    "the couch-toss work belongs to session {} in generation {}; this session may only read and call couch-toss",
                    owner.active_session, owner.generation
                )
            }));
        }
        let is_allowed = self
            .couch_toss_words()
            .as_deref()
            .and_then(subcommand)
            .is_some_and(|name| COMMANDS_DURING_ROTATION.contains(&name));
        let is_pending = workflow.pending_rotation()?.is_some();
        Ok((is_pending && !is_allowed).then(|| {
            format!(
                "{ROTATION_NOTICE}; until then this session may only call couch-toss run, status and stop"
            )
        }))
    }

    fn record_call(
        &self,
        store: &Store,
        has_workflow: bool,
        generation: Option<u64>,
    ) -> Result<Option<SessionRecord>, Error> {
        let missing = || {
            Error::document(
                "INVALID_HOOK_INPUT",
                "the hook input has no permission mode or tool call ID",
            )
        };
        let permission_mode = self.permission_mode.clone().ok_or_else(missing)?;
        let call = self.tool_use_id.clone().ok_or_else(missing)?;
        let effort = self.effort.as_ref().map(|effort| effort.level.clone());
        let starts_run = self.couch_toss_words().as_deref().and_then(subcommand) == Some("run");
        let record = |known: Option<SessionRecord>| {
            let (known, known_effort) =
                known.map_or((None, None), |known| (known.generation, known.effort));
            SessionRecord {
                session: self.session_id.clone(),
                transcript: self.transcript_path.clone(),
                permission_mode,
                effort: effort.or(known_effort),
                generation: generation.or(known),
                call: starts_run.then_some(call),
                stopped: None,
            }
        };
        if has_workflow {
            return store.change_session(&self.session_id, |known| Some(record(known)));
        }
        if !starts_run {
            return Ok(None);
        }
        let first = SessionRecord {
            generation: None,
            ..record(store.session(&self.session_id)?)
        };
        store.record_first_call(first.clone())?;
        Ok(Some(first))
    }

    fn record_work(&self, store: &Store) -> Result<Option<SessionRecord>, Error> {
        let record = store.session(&self.session_id)?;
        if record
            .as_ref()
            .is_none_or(|record| record.stopped.is_none())
        {
            return Ok(record);
        }
        store.change_session(&self.session_id, |record| {
            record.map(|record| SessionRecord {
                stopped: None,
                ..record
            })
        })
    }

    fn record_stop(&self, store: &Store) -> Result<(), Error> {
        let is_supervisor = |task: &BackgroundTask| {
            let words = task.command.as_deref().and_then(couch_toss_words);
            words.as_deref().and_then(subcommand) == Some("run")
        };
        let tasks = self.background_tasks.as_ref();
        let stopped = StoppedTurn {
            at: store::unix_time(),
            has_background_tasks: tasks.is_none_or(|tasks| !tasks.iter().all(is_supervisor)),
        };
        store.change_session(&self.session_id, |record| {
            record.map(|record| SessionRecord {
                stopped: Some(stopped),
                ..record
            })
        })?;
        Ok(())
    }

    fn is_couch_toss(&self) -> bool {
        self.couch_toss_words().is_some()
    }

    fn couch_toss_words(&self) -> Option<Vec<String>> {
        let command = self.tool_input["command"].as_str();
        command
            .filter(|_| self.tool_name.as_deref() == Some("Bash"))
            .and_then(couch_toss_words)
    }
}

fn subcommand(words: &[String]) -> Option<&str> {
    words.get(1).map(String::as_str)
}

fn couch_toss_words(command: &str) -> Option<Vec<String>> {
    let words = simple_command(command)?;
    let program = words.first()?.rsplit('/').next();
    (program == Some(PROGRAM)).then_some(words)
}

fn simple_command(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut rest = command.trim();
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (Some('\''), _) => word.get_or_insert_default().push(c),
            (_, '$') => {
                let name = rest.strip_prefix("HOME")?;
                if name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                    return None;
                }
                word.get_or_insert_default().push(c);
            }
            (_, '`') => return None,
            (Some(_), '\\') => {
                let escaped = rest.chars().next()?;
                rest = &rest[escaped.len_utf8()..];
                word.get_or_insert_default().push(escaped);
            }
            (None, ' ' | '\t') => words.extend(word.take()),
            (None, ';' | '&' | '|' | '<' | '>' | '(' | ')' | '{' | '}' | '\\' | '#')
            | (None, '\n' | '\r') => return None,
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}
