mod document;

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
use crate::protocol::{self, FileReference, RotationReason};
use crate::run::Action;
use crate::store::{self, Rotation, Run, SessionRecord, Workflow};

use document::user_messages;

const HANDOVER_FILE: &str = "handover.toon";
const CONTINUATION_FILE: &str = "continuation.toon";
const MANIFEST_FILE: &str = "manifest.json";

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
