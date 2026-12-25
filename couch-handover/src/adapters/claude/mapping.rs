use std::collections::HashSet;

use serde_json::{Value, json};

use super::super::{
    Adapted, AdaptedFile, UnknownTypes, identifier, object, required_identifier, text,
};
use super::blocks::{
    Block, advisor_result, block_event_id, blocks, has_answers, has_tool_result,
    is_system_reminder, known_blocks, message_blocks, result_blocks,
};
use super::graph::Graph;
use super::origin::{Origin, queued_origin, starts_turn, user_origin};
use super::records::{Identity, flag};
use super::rules::{PEER, provider_versions, rule};
use crate::model::{
    Counts, Error, Event, EventKind, Session, SourceRef, SupportStatus, TurnRange, Warning,
    sort_keys,
};
use crate::snapshot::{Row, invalid_record};

pub(super) fn map<'a>(
    rows: &'a [Row],
    unknown: UnknownTypes,
    identity: Identity,
    graph: &Graph<'a>,
    path: HashSet<usize>,
    copied: HashSet<usize>,
    earlier_rows: impl Iterator<Item = &'a Row>,
) -> Result<Adapted, Error> {
    let mut mapper = Mapper {
        identity: &identity,
        graph,
        earlier_uuids: earlier_rows
            .filter_map(|row| text(&row.value, "uuid"))
            .collect(),
        events: Vec::new(),
        exclusions: Counts::default(),
        warnings: unknown.warnings(&identity.file),
        turns: 0,
        compaction: None,
        question_calls: HashSet::new(),
    };
    mapper.exclusions.add("unknown_record", unknown.total());
    for (index, row) in rows.iter().enumerate() {
        if graph.duplicates.contains(&index) {
            continue;
        }
        let Some(rule) = rule("record", text(&row.value, "type")) else {
            continue;
        };
        if copied.contains(&index) {
            mapper.turns += u64::from(path.contains(&index) && starts_turn(row)?);
        } else if let Some(reason) = rule {
            mapper.exclude(reason);
        } else if path.contains(&index) {
            mapper.map_row(row)?;
        } else {
            mapper.exclude("inactive_branch");
        }
    }

    let total_turns = mapper.turns;
    let exported_turns = || mapper.events.iter().filter_map(|event| event.turn);
    let turn_range = if copied.is_empty() {
        TurnRange::whole(total_turns)
    } else {
        let bounds = exported_turns().min().zip(exported_turns().max());
        bounds.map(|(from, to)| TurnRange { from, to })
    };
    let (provider_versions, unverified) = provider_versions(rows)?;
    let support_status = if unverified == 0 && !provider_versions.is_empty() {
        SupportStatus::Verified
    } else {
        mapper.warnings.push(Warning {
            code: "UNVERIFIED_VERSION",
            file: Some(identity.file.clone()),
            line: None,
            block: None,
            subject: None,
            count: unverified,
            text: "the source records a provider version outside the verified range, or none",
        });
        SupportStatus::Unverified
    };
    Ok(Adapted {
        session: Session {
            session_id: identity.session_id.clone(),
            native_session_id: Some(identity.native_session_id.clone()),
            relation: "selected",
            parent_session_id: None,
            link_event_id: None,
            status: "included",
            turn_range,
            open_turn_id: None,
        },
        files: vec![AdaptedFile {
            file: identity.file.clone(),
            provider_versions,
            support_status,
        }],
        total_turns,
        events: mapper.events,
        duplicate_records: (graph.duplicates.len() + copied.len()) as u64,
        exclusions: mapper.exclusions,
        warnings: mapper.warnings,
    })
}

const QUESTION_TOOL: &str = "AskUserQuestion";

struct Mapper<'a> {
    identity: &'a Identity,
    graph: &'a Graph<'a>,
    earlier_uuids: HashSet<&'a str>,
    events: Vec<Event>,
    exclusions: Counts,
    warnings: Vec<Warning>,
    turns: u64,
    compaction: Option<OpenCompaction>,
    question_calls: HashSet<String>,
}

struct OpenCompaction {
    event: usize,
    has_history: bool,
}

struct Draft {
    block: Option<usize>,
    event_id: String,
    role: &'static str,
    kind: EventKind,
    call_id: Option<String>,
    content: Value,
    holds_user_answer: bool,
    loses_precision: bool,
}

impl Mapper<'_> {
    fn map_row(&mut self, row: &Row) -> Result<(), Error> {
        match text(&row.value, "type") {
            Some("user") => self.map_user(row),
            Some("assistant") => self.map_assistant(row),
            Some("attachment") => self.map_attachment(row),
            _ => self.map_system(row),
        }
    }

    fn map_user(&mut self, row: &Row) -> Result<(), Error> {
        let content = message_blocks(row)?;
        if has_tool_result(&content) {
            return self.map_tool_results(row, &content);
        }
        if flag(row, "isCompactSummary") {
            return self.map_summary(row, &content);
        }
        let kind = match self.in_session(user_origin(row, &content)) {
            Origin::Input => {
                self.turns += 1;
                EventKind::Message
            }
            Origin::AgentPrompt => EventKind::Message,
            Origin::Interruption => EventKind::Lifecycle,
            Origin::Excluded(reason) => {
                self.exclude(reason);
                return Ok(());
            }
            Origin::Unknown(..) => return Ok(()),
        };
        let content = self.message_content(row, &content)?;
        self.push_row_event(row, "user", kind, content)
    }

    fn map_tool_results(&mut self, row: &Row, content: &[Block]) -> Result<(), Error> {
        for block in content {
            match block.name {
                Some("tool_result") => {}
                Some("text" | "image" | "document") => {
                    self.exclude("host_injected");
                    continue;
                }
                _ => continue,
            }
            let fields = block.fields.ok_or_else(|| invalid_record(row.line))?;
            let output = match fields.get("content") {
                None | Some(Value::Null) => Value::Null,
                Some(Value::String(output)) => json!(output),
                Some(_) => {
                    let inner = result_blocks(row, block)?;
                    Value::Array(known_blocks(row, "result_block", &inner)?)
                }
            };
            let status = match fields.get("is_error").and_then(Value::as_bool) {
                Some(true) => Some("error"),
                Some(false) => Some("ok"),
                None => None,
            };
            self.push_result(row, block, content.len(), status, output)?;
        }
        Ok(())
    }

    fn push_result(
        &mut self,
        row: &Row,
        block: &Block,
        block_count: usize,
        status: Option<&str>,
        output: Value,
    ) -> Result<(), Error> {
        let fields = block.fields.ok_or_else(|| invalid_record(row.line))?;
        let pointer = format!("/message/content/{}/content", block.index);
        let call_id = required_identifier(row, fields, "tool_use_id")?;
        self.push(
            row,
            Draft {
                block: Some(block.index),
                event_id: block_event_id(row, block, block_count)?,
                role: "tool",
                kind: EventKind::ToolResult,
                holds_user_answer: self.question_calls.contains(&call_id) && has_answers(row),
                call_id: Some(call_id),
                content: json!({"status": status, "output": output}),
                loses_precision: row.loses_precision(&pointer),
            },
        )
    }

    fn map_summary(&mut self, row: &Row, content: &[Block]) -> Result<(), Error> {
        let summary = self.message_content(row, content)?;
        match self.compaction.take() {
            Some(open) if open.has_history => self.exclude("compaction_summary"),
            Some(open) => self.events[open.event].content["summary"] = summary,
            None => {
                let has_history = self
                    .events
                    .iter()
                    .any(|event| event.kind == EventKind::Message);
                if has_history {
                    self.exclude("compaction_summary");
                } else {
                    self.warn_missing_history(row);
                }
                let summary = if has_history { Value::Null } else { summary };
                let content = json!({"trigger": null, "summary": summary});
                self.push_row_event(row, "system", EventKind::Compaction, content)?;
            }
        }
        Ok(())
    }

    fn map_assistant(&mut self, row: &Row) -> Result<(), Error> {
        let content = message_blocks(row)?;
        for block in &content {
            match rule("assistant_block", block.name) {
                None => continue,
                Some(Some(reason)) => {
                    self.exclude(reason);
                    continue;
                }
                Some(None) => {}
            }
            if block.name == Some("advisor_tool_result") {
                let inner = advisor_result(row, block)?;
                let is_error = inner.name == Some("advisor_tool_result_error");
                let output = Value::Array(known_blocks(row, "result_block", &[inner])?);
                let status = is_error.then_some("error");
                self.push_result(row, block, content.len(), status, output)?;
                continue;
            }

            let event_id = block_event_id(row, block, content.len())?;
            let draft = match (block.text, block.fields) {
                (Some(text), _) => Draft {
                    block: Some(block.index),
                    event_id,
                    role: "assistant",
                    kind: EventKind::Message,
                    call_id: None,
                    content: json!(text),
                    holds_user_answer: false,
                    loses_precision: false,
                },
                (None, Some(fields)) => {
                    let name = text(fields, "name").ok_or_else(|| invalid_record(row.line))?;
                    let input = fields.get("input").cloned().unwrap_or_default();
                    let pointer = format!("/message/content/{}/input", block.index);
                    let call_id = required_identifier(row, fields, "id")?;
                    if name == QUESTION_TOOL {
                        self.question_calls.insert(call_id.clone());
                    }
                    Draft {
                        block: Some(block.index),
                        event_id,
                        role: "assistant",
                        kind: EventKind::ToolCall,
                        call_id: Some(call_id),
                        content: json!({"name": name, "input": sort_keys(input)}),
                        holds_user_answer: false,
                        loses_precision: row.loses_precision(&pointer),
                    }
                }
                (None, None) => return Err(invalid_record(row.line)),
            };
            self.push(row, draft)?;
        }
        Ok(())
    }

    fn map_attachment(&mut self, row: &Row) -> Result<(), Error> {
        let attachment = object(row, "attachment")?;
        match rule("attachment", text(attachment, "type")) {
            None => return Ok(()),
            Some(Some(reason)) => {
                self.exclude(reason);
                return Ok(());
            }
            Some(None) => {}
        }
        match self.in_session(queued_origin(row, attachment)) {
            Origin::Excluded(reason) => self.exclude(reason),
            Origin::Unknown(..) => {}
            _ => {
                let prompt = blocks(row, attachment.get("prompt"))?;
                let content = self.message_content(row, &prompt)?;
                self.push_row_event(row, "user", EventKind::Message, content)?;
            }
        }
        Ok(())
    }

    fn map_system(&mut self, row: &Row) -> Result<(), Error> {
        match rule("system", text(&row.value, "subtype")) {
            None => return Ok(()),
            Some(Some(reason)) => {
                self.exclude(reason);
                return Ok(());
            }
            Some(None) => {}
        }
        let index = self.graph.by_uuid[required_identifier(row, &row.value, "uuid")?.as_str()];
        let logical_parent = text(&row.value, "logicalParentUuid");
        let is_in_ancestor = logical_parent.is_some_and(|uuid| self.earlier_uuids.contains(uuid));
        let parent = self.graph.parent(index)?;
        let has_history = is_in_ancestor || parent.is_some_and(|parent| parent < index);
        if !has_history {
            self.warn_missing_history(row);
        }
        let metadata = row.value.get("compactMetadata").and_then(Value::as_object);
        let trigger = metadata.and_then(|metadata| text(metadata, "trigger"));
        self.compaction = Some(OpenCompaction {
            event: self.events.len(),
            has_history,
        });
        let content = json!({"trigger": trigger, "summary": null});
        self.push_row_event(row, "system", EventKind::Compaction, content)
    }

    fn message_content(&mut self, row: &Row, content: &[Block]) -> Result<Value, Error> {
        let mut kept = Vec::new();
        for block in content {
            let is_reminder = content.len() > 1 && block.text.is_some_and(is_system_reminder);
            if is_reminder {
                self.exclude("system_reminder");
            } else {
                kept.push(*block);
            }
        }
        kept.retain(|block| rule("user_block", block.name).is_some());
        if let [
            Block {
                text: Some(text), ..
            },
        ] = kept[..]
        {
            return Ok(json!(text));
        }
        Ok(Value::Array(known_blocks(row, "user_block", &kept)?))
    }

    fn push_row_event(
        &mut self,
        row: &Row,
        role: &'static str,
        kind: EventKind,
        content: Value,
    ) -> Result<(), Error> {
        let draft = Draft {
            block: None,
            event_id: required_identifier(row, &row.value, "uuid")?,
            role,
            kind,
            call_id: None,
            content,
            holds_user_answer: false,
            loses_precision: false,
        };
        self.push(row, draft)
    }

    fn push(&mut self, row: &Row, draft: Draft) -> Result<(), Error> {
        self.events.push(Event {
            seq: 0,
            session_id: Some(self.identity.session_id.clone()),
            source_host: None,
            source_ref: SourceRef {
                file: self.identity.file.clone(),
                line: row.line,
                block: draft.block.map(|block| block as u64),
            },
            event_id: Some(draft.event_id),
            turn_id: (self.turns > 0).then(|| format!("turn-{}", self.turns)),
            timestamp: identifier(row, "timestamp")?.map(str::to_owned),
            role: Some(draft.role.to_owned()),
            kind: draft.kind,
            parent_id: identifier(row, "parentUuid")?.map(str::to_owned),
            call_id: draft.call_id,
            content: draft.content,
            turn: (self.turns > 0).then_some(self.turns),
            holds_user_answer: draft.holds_user_answer,
            loses_precision: draft.loses_precision,
        });
        Ok(())
    }

    fn in_session<'a>(&self, origin: Origin<'a>) -> Origin<'a> {
        match origin {
            Origin::Excluded(reason) if Some(reason) == PEER && self.identity.is_agent => {
                Origin::AgentPrompt
            }
            origin => origin,
        }
    }

    fn exclude(&mut self, reason: &str) {
        self.exclusions.add(reason, 1);
    }

    fn warn_missing_history(&mut self, row: &Row) {
        self.warnings.push(Warning {
            code: "HISTORY_MAY_BE_MISSING",
            file: Some(self.identity.file.clone()),
            line: Some(row.line),
            block: None,
            subject: None,
            count: 1,
            text: "the rows before this compaction are not in the source",
        });
    }
}
