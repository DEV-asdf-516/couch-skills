use std::path::{Path, PathBuf};

use clap::Parser;
use couch_handover::cli::Options;
use couch_handover::encode::decode_document;
use couch_handover::model::Error;
use couch_handover::redact::Redactor;
use couch_handover::tokens::Tokenizer;
use couch_handover::{Content, export};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::Config;
use crate::outbound::sha256;
use crate::protocol::{
    self, Budget, Continuation, FileReference, Message, RotationReason, UserMessage,
};
use crate::run::{Action, LEDGER_FILE, load_ledger, read_round};
use crate::snapshot::{Scope, run_path, scope_file};
use crate::store::{
    self, Effect, EffectOutcome, Mapping, Rotation, Run, SessionRecord, WORKFLOW_FILE, Workflow,
    WorkflowRecord,
};

const HANDOVER_FILE: &str = "handover.toon";
const CONTINUATION_FILE: &str = "continuation.toon";
const MANIFEST_FILE: &str = "manifest.json";
const TOKENS_BESIDE_TEXT: usize = 8;

#[derive(Clone, Copy)]
pub struct Handover<'a> {
    pub workflow: &'a Workflow,
    pub config: &'a Config,
    pub run: &'a Run,
    pub rotation: &'a Rotation,
    pub source: &'a SessionRecord,
    pub worktree: &'a Path,
    pub action: Option<&'a Action>,
    pub checks_to_repeat: &'a [String],
    pub prompt: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub rotation_id: String,
    pub worktree: String,
    pub code_state: Option<String>,
    pub first_input_estimated_tokens: usize,
    pub tokenizer: String,
    pub files: Vec<FileReference>,
}

pub fn prepare(handover: &Handover) -> Result<String, Error> {
    let Handover {
        rotation, source, ..
    } = handover;
    let text = export_session(&source.transcript).map_err(|error| {
        blocked(format!(
            "the session {} could not be exported: {}: {}",
            source.session, error.code, error.message
        ))
    })?;
    let messages = match rotation.request.reason {
        RotationReason::EntryContext => user_messages(&decode_document(&text)?),
        RotationReason::ContextLimit => Vec::new(),
    };
    let handover_file = handover.store(HANDOVER_FILE, &text)?;
    let document = handover.document(handover_file.clone())?;
    let (continuation, tokens) = handover.fit(document, messages)?;
    let manifest = Manifest {
        rotation_id: rotation.rotation_id.clone(),
        worktree: handover.worktree.to_string_lossy().into_owned(),
        code_state: rotation.code_state.clone(),
        first_input_estimated_tokens: tokens,
        tokenizer: Tokenizer::default().name().to_owned(),
        files: vec![
            handover_file,
            handover.store(CONTINUATION_FILE, &continuation)?,
        ],
    };
    let manifest = json!(manifest).to_string();
    Ok(handover.store(MANIFEST_FILE, &manifest)?.sha256)
}

pub fn verify(workflow: &Workflow, rotation: &Rotation, worktree: &Path) -> Result<(), Error> {
    let damaged = || blocked("the handover files do not match their recorded hashes");
    let manifest = read(workflow, rotation, MANIFEST_FILE)?;
    if Some(sha256(manifest.as_bytes())) != rotation.manifest_sha256 {
        return Err(damaged());
    }
    let manifest: Manifest = serde_json::from_str(&manifest).map_err(|_| damaged())?;
    if Path::new(&manifest.worktree) != worktree {
        return Err(blocked("the handover belongs to another worktree"));
    }
    for file in &manifest.files {
        let text = read(workflow, rotation, &file.name)?;
        if sha256(text.as_bytes()) != file.sha256 {
            return Err(damaged());
        }
    }
    Ok(())
}

pub fn continuation_path(workflow: &Workflow, rotation: &Rotation) -> PathBuf {
    workflow.directory().join(rotation.file(CONTINUATION_FILE))
}

pub fn turn(
    workflow: &Workflow,
    rotation_id: &str,
    turn: u64,
    include_tools: bool,
) -> Result<String, Error> {
    let rotations = workflow.rotations()?;
    let rotation = rotations
        .iter()
        .find(|rotation| rotation.rotation_id == rotation_id)
        .ok_or_else(|| {
            Error::selection("ROTATION_NOT_FOUND", "the workflow has no such rotation")
        })?;
    let document = decode_document(&read(workflow, rotation, HANDOVER_FILE)?)?;
    let mut events = events(&document).to_vec();
    events.retain(|event| {
        turn_of(event) == Some(turn) && (include_tools || event["kind"] == "message")
    });
    if events.is_empty() {
        return Err(Error::selection(
            "TURN_NOT_FOUND",
            "the handover has no message in this turn",
        ));
    }
    protocol::encode(&json!({"rotation_id": rotation_id, "turn": turn, "events": events}))
}

fn export_session(transcript: &str) -> Result<String, Error> {
    let arguments = [
        "couch-handover",
        "--provider",
        "claude",
        "--input",
        transcript,
        "--include-tools",
        "--stdout",
    ];
    let options = Options::try_parse_from(arguments)
        .map_err(|error| couch_handover::cli::usage_error(&error))?;
    let failed = || Error::document("ENCODE_FAILED", "the export is not one text document");
    match export(&options, &Redactor::built_in())?.content {
        Content::Document(document) => String::from_utf8(document.bytes).map_err(|_| failed()),
        Content::Parts(_) => Err(failed()),
    }
}

impl Handover<'_> {
    fn store(&self, name: &str, text: &str) -> Result<FileReference, Error> {
        let file = self.rotation.file(name);
        let previous = self.workflow.read_text(&file)?;
        let generation = self.rotation.source_generation;
        self.workflow
            .write_text(&file, generation, previous.as_deref(), text)?;
        Ok(self.reference(name, &file, text))
    }

    fn reference(&self, name: &str, file: &str, text: &str) -> FileReference {
        FileReference {
            name: name.to_owned(),
            path: self
                .workflow
                .directory()
                .join(file)
                .to_string_lossy()
                .into_owned(),
            sha256: sha256(text.as_bytes()),
        }
    }

    fn document(&self, handover_file: FileReference) -> Result<Continuation, Error> {
        let Self {
            workflow,
            config,
            run,
            rotation,
            ..
        } = self;
        let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let record = record
            .ok_or_else(|| store::unreadable(&workflow.directory().join(WORKFLOW_FILE)))?
            .value;
        let scope = workflow.read::<Scope>(&scope_file(&run.run_id))?;
        let scope = scope.map(|scope| scope.value);
        let mapping = workflow.read::<Mapping>(&store::mapping_file(&run.provider))?;
        let ledger = load_ledger(workflow, &run.run_id)?;

        let mut references = vec![handover_file];
        let ledger_file = run_path(&run.run_id, LEDGER_FILE);
        if let Some(text) = workflow.read_text(&ledger_file)? {
            references.push(self.reference(LEDGER_FILE, &ledger_file, &text));
        }
        let entry = workflow.rotations()?.into_iter().find(|entry| {
            entry.is_transferred() && entry.request.reason == RotationReason::EntryContext
        });
        if let Some(entry) = entry {
            let file = entry.file(HANDOVER_FILE);
            if let Some(text) = workflow.read_text(&file)? {
                references.push(self.reference(&entry.rotation_id, &file, &text));
            }
        }

        Ok(Continuation {
            workflow_id: record.workflow_id,
            rotation_id: rotation.rotation_id.clone(),
            root_session_id: record.root_session,
            source_session_id: rotation.request.source_session.clone(),
            source_generation: rotation.source_generation,
            reason: rotation.request.reason,
            observed_context_tokens: rotation.request.tokens,
            worktree: self.worktree.to_string_lossy().into_owned(),
            code_state: rotation.code_state.clone(),
            run_id: Some(run.run_id.clone()),
            provider: run.provider.clone(),
            project_url: Some(config.project_url.clone()),
            chat_url: mapping.map(|mapping| mapping.value.chat_url),
            round: (run.round > 0).then_some(run.round),
            phase: text_of(&json!(run.phase)),
            snapshot_id: self.snapshot_id()?,
            request_id: run.request_id.clone(),
            request_state: self.request_state()?,
            next_action: match self.action {
                Some(action) => text_of(&json!(action)["action"]),
                None => "NONE".to_owned(),
            },
            goal: scope.as_ref().map(|scope| scope.goal.clone()),
            scope: scope
                .as_ref()
                .map_or_else(Vec::new, |one| one.paths.clone()),
            constraints: scope.map_or_else(Vec::new, |scope| scope.criteria),
            findings: ledger.open().cloned().collect(),
            checks_to_repeat: self.checks_to_repeat.to_vec(),
            budgets: self.budgets(),
            messages: Vec::new(),
            omitted_turns: Vec::new(),
            references,
        })
    }

    fn snapshot_id(&self) -> Result<Option<String>, Error> {
        let run = self.run;
        if run.round == 0 {
            return Ok(None);
        }
        let round = read_round(self.workflow, &run.run_id, run.round)?;
        let mut messages = round.messages.iter();
        let message = messages.find(|message| Some(&message.request_id) == run.request_id.as_ref());
        Ok(message.map(|message| round.manifests[message.manifest].snapshot_id.clone()))
    }

    fn request_state(&self) -> Result<Option<String>, Error> {
        let Some(request_id) = &self.run.request_id else {
            return Ok(None);
        };
        let journal = self.workflow.journal()?.value;
        let mut sends = journal.entries.iter();
        let send = sends.find(|entry| entry.effect == Effect::Send && entry.id == *request_id);
        let outcome = send.map_or(EffectOutcome::NotDone, |send| {
            send.outcome.unwrap_or(EffectOutcome::Unknown)
        });
        Ok(Some(text_of(&json!(outcome))))
    }

    fn budgets(&self) -> Vec<Budget> {
        let Self { config, run, .. } = self;
        let limits = &config.limits;
        [
            (
                "max_context_requests",
                run.context_requests,
                limits.max_context_requests,
            ),
            (
                "max_no_progress_rounds",
                run.no_progress_rounds,
                limits.max_no_progress_rounds,
            ),
            (
                "max_format_corrections",
                run.format_corrections,
                limits.max_format_corrections,
            ),
            (
                "max_rotations",
                run.rotations.len() as u32,
                limits.max_rotations,
            ),
        ]
        .map(|(name, used, limit)| Budget {
            name: name.to_owned(),
            used: u64::from(used),
            limit: u64::from(limit),
        })
        .to_vec()
    }

    fn fit(
        &self,
        mut document: Continuation,
        messages: Vec<UserMessage>,
    ) -> Result<(String, usize), Error> {
        let budget = self.config.rotation.bootstrap_budget_tokens;
        let budget = usize::try_from(budget).unwrap_or(usize::MAX);
        let tokenizer = Tokenizer::default();
        let prompt_tokens = tokenizer.count(self.prompt);
        let encode = |document: &Continuation| -> Result<(String, usize), Error> {
            let text = Message::Continuation(Box::new(document.clone())).encode()?;
            let tokens = tokenizer.count(&text) + prompt_tokens;
            Ok((text, tokens))
        };

        let turns = |messages: &[UserMessage]| -> Vec<u64> {
            let mut turns: Vec<_> = messages.iter().map(|message| message.turn).collect();
            turns.dedup();
            turns
        };
        document.omitted_turns = turns(&messages);
        let (_, mandatory) = encode(&document)?;
        let mut free = budget.saturating_sub(mandatory);
        let mut omitted = Vec::new();
        for message in messages.into_iter().rev() {
            let text = json!(message.text).to_string();
            let tokens = tokenizer.count(&text) + TOKENS_BESIDE_TEXT;
            if tokens <= free {
                free -= tokens;
                document.messages.insert(0, message);
            } else {
                omitted.insert(0, message);
            }
        }
        loop {
            document.omitted_turns = turns(&omitted);
            let (text, tokens) = encode(&document)?;
            if tokens <= budget {
                return Ok((text, tokens));
            }
            if document.messages.is_empty() {
                return Err(blocked(format!(
                    "the fields that a new session needs take about {tokens} tokens, more than bootstrap_budget_tokens {budget}"
                )));
            }
            omitted.push(document.messages.remove(0));
            omitted.sort_by_key(|message| message.turn);
        }
    }
}

fn user_messages(document: &Value) -> Vec<UserMessage> {
    let events = events(document).iter();
    let events = events.filter(|event| event["kind"] == "message" && event["role"] == "user");
    events
        .filter_map(|event| {
            Some(UserMessage {
                turn: turn_of(event)?,
                text: message_text(&event["content"]),
            })
        })
        .collect()
}

fn message_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let blocks = content.as_array().into_iter().flatten();
    let texts: Vec<_> = blocks
        .map(|block| match block["text"].as_str() {
            Some(text) => text.to_owned(),
            None => format!("[{}]", text_of(&block["type"])),
        })
        .collect();
    texts.join("\n")
}

fn events(document: &Value) -> &[Value] {
    document["events"].as_array().map_or(&[], Vec::as_slice)
}

fn turn_of(event: &Value) -> Option<u64> {
    let turn = event["turn_id"].as_str()?;
    turn.strip_prefix("turn-")?.parse().ok()
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn read(workflow: &Workflow, rotation: &Rotation, name: &str) -> Result<String, Error> {
    let file = rotation.file(name);
    let text = workflow.read_text(&file)?;
    text.ok_or_else(|| store::unreadable(&workflow.directory().join(file)))
}

fn blocked(message: impl Into<String>) -> Error {
    Error::source("BLOCKED_HANDOVER", message)
}
