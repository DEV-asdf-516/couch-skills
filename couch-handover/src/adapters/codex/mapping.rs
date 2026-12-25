use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::super::{Adapted, AdaptedFile, UnknownTypes, identifier, text};
use super::blocks::{has_answers, image_output, known_blocks, mcp_output, message_content};
use super::entry::{Entry, find_unknown_types};
use super::rules::{PEER, is_verified_version, rule};
use super::thread::{Thread, session_meta};
use crate::model::{
    Counts, Error, Event, EventKind, Session, SourceRef, SupportStatus, TurnRange, Warning,
    sort_keys,
};
use crate::snapshot::invalid_record;

pub(super) fn map<'a>(
    entries: &[Vec<Entry<'a>>],
    unknown: UnknownTypes,
    thread: &Thread<'a>,
) -> Result<Adapted, Error> {
    let mut mapper = Mapper {
        thread,
        call_ids: thread.call_ids()?,
        turns: HashMap::new(),
        current_turn: None,
        reached_turn: 0,
        open_turn: None,
        is_compaction_open: false,
        question_calls: HashSet::new(),
        events: Vec::new(),
        duplicate_records: 0,
        exclusions: Counts::default(),
        warnings: Vec::new(),
    };
    let files = mapper.files(entries)?;
    let total_turns = mapper.number_turns()?;
    let duplicates = thread.duplicates()?;
    mapper.duplicate_records = duplicates.len() as u64;
    for (index, (segment, entry)) in thread.active.iter().enumerate() {
        if !duplicates.contains(&index) {
            mapper.map(*segment, entry)?;
        }
    }
    mapper.exclusions.add("inactive_branch", thread.rewound);
    mapper.exclusions.add("unknown_record", unknown.total());

    Ok(Adapted {
        files,
        session: Session {
            session_id: thread.session_id.clone(),
            native_session_id: thread.native_session_id.clone(),
            relation: "selected",
            parent_session_id: None,
            link_event_id: None,
            status: "included",
            turn_range: TurnRange::whole(total_turns),
            open_turn_id: mapper
                .open_turn
                .filter(|turn_id| !thread.ended_later.contains(turn_id.as_str())),
        },
        total_turns,
        events: mapper.events,
        duplicate_records: mapper.duplicate_records,
        exclusions: mapper.exclusions,
        warnings: mapper.warnings,
    })
}

const QUESTION_TOOL: &str = "request_user_input";

struct Mapper<'a> {
    thread: &'a Thread<'a>,
    call_ids: HashSet<&'a str>,
    turns: HashMap<&'a str, u64>,
    current_turn: Option<&'a str>,
    reached_turn: u64,
    open_turn: Option<String>,
    is_compaction_open: bool,
    question_calls: HashSet<&'a str>,
    events: Vec<Event>,
    duplicate_records: u64,
    exclusions: Counts,
    warnings: Vec<Warning>,
}

struct Draft<'a> {
    role: &'static str,
    kind: EventKind,
    call_id: Option<&'a str>,
    content: Value,
    holds_user_answer: bool,
    lossy_fields: &'static [&'static str],
}

impl Draft<'_> {
    fn new(role: &'static str, kind: EventKind, content: Value) -> Self {
        Self {
            role,
            kind,
            call_id: None,
            content,
            holds_user_answer: false,
            lossy_fields: &[],
        }
    }
}

impl<'a> Mapper<'a> {
    fn files(&mut self, segments: &[Vec<Entry<'a>>]) -> Result<Vec<AdaptedFile>, Error> {
        let mut files = Vec::with_capacity(segments.len());
        for (index, entries) in segments.iter().enumerate() {
            let file = &self.thread.files[index];
            let mut unknown = UnknownTypes::default();
            for entry in entries {
                find_unknown_types(entry, &mut unknown)?;
            }
            self.warnings.extend(unknown.warnings(file));

            let version = session_meta(entries)?.identifier("cli_version")?;
            let is_verified = version.is_some_and(is_verified_version);
            if !is_verified {
                self.warnings.push(Warning {
                    code: "UNVERIFIED_VERSION",
                    file: Some(file.clone()),
                    line: None,
                    block: None,
                    subject: None,
                    count: version.iter().len() as u64,
                    text: "the source records a provider version outside the verified range, or none",
                });
            }
            files.push(AdaptedFile {
                file: file.clone(),
                provider_versions: version.into_iter().map(str::to_owned).collect(),
                support_status: if is_verified {
                    SupportStatus::Verified
                } else {
                    SupportStatus::Unverified
                },
            });
        }
        if let Some((segment, line, text)) = self.thread.missing_base {
            self.warn(segment, line, "BASE_NOT_INCLUDED", text);
        }
        Ok(files)
    }

    fn number_turns(&mut self) -> Result<u64, Error> {
        let mut total = 0;
        for (_, entry) in &self.thread.active {
            if !entry.is("item", "UserMessage") {
                continue;
            }
            let turn_id = entry
                .turn_id()?
                .ok_or_else(|| invalid_record(entry.row.line))?;
            self.turns.entry(turn_id).or_insert_with(|| {
                total += 1;
                total
            });
        }
        Ok(total)
    }

    fn enter_turn(&mut self, turn_id: &'a str) {
        self.current_turn = Some(turn_id);
        self.reached_turn = *self.turns.entry(turn_id).or_insert(self.reached_turn);
    }

    fn map(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        let line = entry.row.line;
        if entry.is("event", "task_started") {
            let turn_id = entry.turn_id()?.ok_or_else(|| invalid_record(line))?;
            self.enter_turn(turn_id);
            self.open_turn = Some(turn_id.to_owned());
        }
        match rule(entry.place, entry.name) {
            None => return Ok(()),
            Some(Some(reason)) => {
                self.exclude(reason);
                return Ok(());
            }
            Some(None) => {}
        }
        match (entry.place, entry.name.unwrap_or_default()) {
            ("item", "ContextCompaction") if self.is_compaction_open => {
                self.is_compaction_open = false;
                self.duplicate_records += 1;
                Ok(())
            }
            ("item", "ContextCompaction") => self.map_compaction(segment, entry),
            ("item", "UserMessage" | "AgentMessage") => self.map_message_item(segment, entry),
            ("item", _) => self.map_execution(segment, entry),
            ("event", _) => self.map_turn_end(segment, entry),
            ("response", "message") => self.map_response_message(segment, entry),
            ("response", "agent_message") => self.map_agent_message(segment, entry),
            ("response", name) if name.ends_with("_output") => self.map_output(segment, entry),
            ("response", _) => self.map_call(segment, entry),
            _ => {
                self.is_compaction_open = true;
                self.map_compaction(segment, entry)
            }
        }
    }

    fn map_message_item(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        if entry.is("item", "AgentMessage") {
            let mut content = known_blocks(entry, "agent_block", &entry.blocks("content")?)?;
            let questions = entry.body.get("questions").filter(|value| !value.is_null());
            if let Some(questions) = questions {
                content.push(json!({"type": "questions", "questions": questions}));
            }
            let draft = Draft {
                lossy_fields: &["questions"],
                ..Draft::new("assistant", EventKind::Message, message_content(content))
            };
            return self.push(segment, entry, draft);
        }
        if let Some(turn_id) = entry.turn_id()? {
            self.enter_turn(turn_id);
        }
        let content = known_blocks(entry, "user_block", &entry.blocks("content")?)?;
        let draft = Draft::new("user", EventKind::Message, message_content(content));
        self.push(segment, entry, draft)
    }

    fn map_response_message(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        match rule("response_role", text(entry.body, "role")) {
            None => return Ok(()),
            Some(Some(reason)) => {
                self.exclude(reason);
                return Ok(());
            }
            Some(None) => {}
        }
        self.warn(
            segment,
            entry.row.line,
            "UNPAIRED_REPRESENTATION",
            "this assistant message is recorded only as a response record",
        );
        let content = known_blocks(entry, "response_block", &entry.blocks("content")?)?;
        let draft = Draft::new("assistant", EventKind::Message, message_content(content));
        self.push(segment, entry, draft)
    }

    fn map_agent_message(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        if !self.thread.is_subagent {
            self.exclude(PEER);
            return Ok(());
        }
        let content = known_blocks(entry, "response_block", &entry.blocks("content")?)?;
        let draft = Draft::new("user", EventKind::Message, message_content(content));
        self.push(segment, entry, draft)
    }

    fn map_call(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        let call_id = entry.identifier("call_id")?;
        let (name, input_key) = match entry.name {
            Some("function_call") => (text(entry.body, "name"), "arguments"),
            Some("custom_tool_call") => (text(entry.body, "name"), "input"),
            Some("tool_search_call") => (Some("tool_search"), "arguments"),
            _ => (Some("web_search"), "action"),
        };
        let name = name.ok_or_else(|| invalid_record(entry.row.line))?;
        if name == QUESTION_TOOL {
            self.question_calls.extend(call_id);
        }
        let input = entry.body.get(input_key).cloned().unwrap_or_default();
        let content = json!({"name": name, "input": sort_keys(input)});
        let draft = Draft {
            call_id,
            lossy_fields: &["arguments", "input", "action"],
            ..Draft::new("assistant", EventKind::ToolCall, content)
        };
        self.push(segment, entry, draft)
    }

    fn map_output(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        let call_id = entry.identifier("call_id")?;
        let output = if entry.name == Some("tool_search_output") {
            sort_keys(entry.body.get("tools").cloned().unwrap_or_default())
        } else {
            match entry.body.get("output") {
                None | Some(Value::Null) => Value::Null,
                Some(Value::String(output)) => json!(output),
                Some(_) => {
                    let blocks = entry.blocks("output")?;
                    Value::Array(known_blocks(entry, "response_block", &blocks)?)
                }
            }
        };
        let status = match text(entry.body, "status") {
            Some("completed") => Some("ok"),
            Some("failed") => Some("error"),
            Some("in_progress") => Some("running"),
            _ => None,
        };
        let is_question = call_id.is_some_and(|id| self.question_calls.contains(id));
        let draft = Draft {
            call_id,
            holds_user_answer: is_question && output.as_str().is_some_and(has_answers),
            lossy_fields: &["tools"],
            ..Draft::new(
                "tool",
                EventKind::ToolResult,
                json!({"status": status, "output": output}),
            )
        };
        self.push(segment, entry, draft)
    }

    fn map_execution(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        let kind = text(entry.body, "kind");
        let is_extension = entry.is("item", "Extension");
        if is_extension && rule("extension", kind).is_none() {
            return Ok(());
        }
        let name = if is_extension { kind } else { entry.name };
        let (input, output) = match name.unwrap_or_default() {
            "CommandExecution" => (
                entry.fields(&["command", "cwd", "source"]),
                entry.fields(&["exit_code", "aggregated_output"]),
            ),
            "FileChange" => (
                entry.fields(&["changes"]),
                entry.fields(&["stdout", "stderr"]),
            ),
            "McpToolCall" => (
                entry.fields(&["server", "tool", "arguments"]),
                mcp_output(entry)?,
            ),
            "WebSearch" | "web.search" => {
                let results = entry.body.get("results").cloned();
                (
                    entry.fields(&["query", "action"]),
                    sort_keys(results.unwrap_or_default()),
                )
            }
            "image_gen.generation" => (
                entry.fields(&["revisedPrompt", "transparentBackground", "inputImages"]),
                image_output(entry),
            ),
            "ImageView" => (entry.fields(&["path"]), Value::Null),
            _ => (entry.fields(&["durationMs"]), Value::Null),
        };
        let content = json!({
            "name": name,
            "input": input,
            "status": text(entry.body, "status"),
            "output": output,
        });
        let item_id = entry.identifier("id")?;
        let draft = Draft {
            call_id: item_id.filter(|id| self.call_ids.contains(id)),
            lossy_fields: &[
                "exit_code",
                "changes",
                "arguments",
                "result/structuredContent",
                "error",
                "action",
                "results",
                "inputImages",
                "failure",
                "durationMs",
            ],
            ..Draft::new("tool", EventKind::ToolExecution, content)
        };
        self.push(segment, entry, draft)
    }

    fn map_turn_end(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        let turn_id = entry.turn_id()?;
        if self.open_turn.as_deref() == turn_id {
            self.open_turn = None;
        }
        let content = if entry.is("event", "turn_aborted") {
            json!({"type": "turn_aborted", "text": text(entry.body, "reason")})
        } else {
            let error = entry.body.get("error").filter(|error| !error.is_null());
            let Some(error) = error else {
                self.exclude("telemetry");
                return Ok(());
            };
            let message = error.get("message").and_then(Value::as_str);
            json!({"type": "turn_error", "text": message.or(error.as_str())})
        };
        let draft = Draft::new("system", EventKind::Lifecycle, content);
        self.push(segment, entry, draft)
    }

    fn map_compaction(&mut self, segment: usize, entry: &Entry<'a>) -> Result<(), Error> {
        let has_messages = self
            .events
            .iter()
            .any(|event| event.kind == EventKind::Message);
        let has_history = (has_messages || self.thread.is_base_read) && !self.thread.lacks_history;
        let recorded = text(entry.body, "message").filter(|summary| !summary.is_empty());
        if !has_history {
            self.warn(
                segment,
                entry.row.line,
                "HISTORY_MAY_BE_MISSING",
                "the rows before this compaction are not in the source",
            );
        } else if recorded.is_some() {
            self.exclude("compaction_summary");
        }
        let summary = recorded.filter(|_| !has_history);
        let content = json!({"trigger": null, "summary": summary});
        let draft = Draft::new("system", EventKind::Compaction, content);
        self.push(segment, entry, draft)
    }

    fn push(&mut self, segment: usize, entry: &Entry<'a>, draft: Draft) -> Result<(), Error> {
        let turn_id = entry.turn_id()?.or(self.current_turn);
        let number = turn_id.and_then(|id| self.turns.get(id)).copied();
        let turn = Some(number.unwrap_or(self.reached_turn)).filter(|turn| *turn > 0);
        let loses_precision = draft.lossy_fields.iter().any(|field| {
            let pointer = format!("{}/{field}", entry.pointer);
            entry.row.loses_precision(&pointer)
        });
        self.events.push(Event {
            seq: 0,
            session_id: Some(self.thread.session_id.clone()),
            source_host: None,
            source_ref: SourceRef {
                file: self.thread.files[segment].clone(),
                line: entry.row.line,
                block: None,
            },
            event_id: entry.identifier("id")?.map(str::to_owned),
            turn_id: turn.and(turn_id).map(str::to_owned),
            timestamp: identifier(entry.row, "timestamp")?.map(str::to_owned),
            role: Some(draft.role.to_owned()),
            kind: draft.kind,
            parent_id: None,
            call_id: draft.call_id.map(str::to_owned),
            content: draft.content,
            turn,
            holds_user_answer: draft.holds_user_answer,
            loses_precision,
        });
        Ok(())
    }

    fn exclude(&mut self, reason: &str) {
        self.exclusions.add(reason, 1);
    }

    fn warn(&mut self, segment: usize, line: u64, code: &'static str, text: &'static str) {
        self.warnings.push(Warning {
            code,
            file: Some(self.thread.files[segment].clone()),
            line: Some(line),
            block: None,
            subject: None,
            count: 1,
            text,
        });
    }
}
