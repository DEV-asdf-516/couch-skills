use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::super::{UnknownTypes, identifier, is_identifier, object, text};
use super::blocks::{advisor_result, blocks, has_tool_result, message_blocks, result_blocks};
use super::origin::{Origin, queued_origin, user_origin};
use super::rules::rule;
use crate::model::{AncestorLink, Error, SessionHead};
use crate::snapshot::{Row, Snapshot};

const ANCESTOR_LINKS: [&str; 3] = ["fork", "resume", "compact"];

pub fn is_record(record: &Map<String, Value>) -> bool {
    text(record, "sessionId").is_some() && text(record, "type").is_some()
}

pub(in crate::adapters) fn release_bodies(record: &mut Map<String, Value>) {
    for (holder, key) in [("message", "content"), ("attachment", "prompt")] {
        let content = record.get_mut(holder).and_then(|held| held.get_mut(key));
        release_block_data(content);
    }
    if let Some(Value::Object(mut result)) = record.remove("toolUseResult") {
        let read_later = ["agentId", "answers"]
            .into_iter()
            .filter_map(|key| result.remove_entry(key))
            .collect();
        record.insert("toolUseResult".to_owned(), Value::Object(read_later));
    }
}

fn release_block_data(content: Option<&mut Value>) {
    let blocks = content.and_then(Value::as_array_mut);
    for block in blocks.into_iter().flatten() {
        match block.get("type").and_then(Value::as_str) {
            Some("tool_result") => release_block_data(block.get_mut("content")),
            Some("image" | "document") => {
                let source = block.get_mut("source");
                if let Some(Value::String(data)) = source.and_then(|it| it.get_mut("data")) {
                    *data = Sha256::digest(data.as_bytes())
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                }
            }
            _ => {}
        }
    }
}

pub fn head(records: &[Map<String, Value>], is_whole: bool) -> Option<SessionHead> {
    let is_graph_row = |record: &&Map<String, Value>| record.contains_key("uuid");
    let first = records.iter().find(is_graph_row);
    let first = first.or_else(|| records.iter().find(|record| is_whole && is_record(record)))?;
    let is_child = first.get("isSidechain") == Some(&Value::Bool(true));
    let agent_id = text(first, "agentId").filter(|_| is_child);
    let session_id = agent_id.or(text(first, "sessionId"));
    Some(SessionHead {
        session_id: session_id.filter(|id| is_identifier(id))?.to_owned(),
        cwd: records.iter().find_map(recorded_cwd).map(str::to_owned),
        is_child,
        is_rewind: false,
    })
}

pub fn session_id(snapshot: &Snapshot) -> Option<String> {
    let identity = Identity::of(&snapshot.rows).ok()?;
    Some(identity.session_id)
}

pub fn ancestors(snapshot: &Snapshot) -> Vec<AncestorLink> {
    let mut links: Vec<AncestorLink> = Vec::new();
    for row in &snapshot.rows {
        if text(&row.value, "type") != Some("derived-from") {
            continue;
        }
        let sessions = row.value.get("sessions").and_then(Value::as_array);
        for session in sessions.into_iter().flatten().filter_map(Value::as_object) {
            let is_ancestor = text(session, "via").is_some_and(|via| ANCESTOR_LINKS.contains(&via));
            let session_id = text(session, "id").unwrap_or_default();
            if is_ancestor && links.iter().all(|link| link.session_id != session_id) {
                links.push(AncestorLink {
                    session_id: session_id.to_owned(),
                    end_ordinal: None,
                    file_index: 0,
                    line: row.line,
                });
            }
        }
    }
    links
}

pub fn started_agents(snapshot: &Snapshot) -> HashMap<String, String> {
    let agent = |row: &Row| {
        let result = row.value.get("toolUseResult")?.as_object()?;
        let agent_id = text(result, "agentId")?;
        let content = message_blocks(row).ok()?;
        let mut calls = content.iter().filter_map(|block| block.fields);
        let call_id = calls.find_map(|fields| text(fields, "tool_use_id"))?;
        Some((call_id.to_owned(), agent_id.to_owned()))
    };
    snapshot.rows.iter().filter_map(agent).collect()
}

pub fn start_call(agent_metadata: &Map<String, Value>) -> Option<&str> {
    text(agent_metadata, "toolUseId")
}

pub fn recorded_cwd(record: &Map<String, Value>) -> Option<&str> {
    text(record, "cwd")
}

pub fn recorded_time(record: &Map<String, Value>) -> Option<&str> {
    text(record, "timestamp")
}

pub(super) fn find_unknown_types(row: &Row, unknown: &mut UnknownTypes) -> Result<(), Error> {
    let line = row.line;
    let mut check = |place: &'static str, name: Option<&str>| {
        let known = rule(place, name).is_some();
        if !known {
            unknown.add(place, name, line);
        }
        known
    };

    let record_type = text(&row.value, "type");
    check("record", record_type);
    match record_type {
        Some("system") => {
            check("system", text(&row.value, "subtype"));
        }
        Some("attachment") => {
            let attachment = object(row, "attachment")?;
            let name = text(attachment, "type");
            check("attachment", name);
            if name == Some("queued_command") {
                for block in blocks(row, attachment.get("prompt"))? {
                    check("user_block", block.name);
                }
                if let Origin::Unknown(place, name) = queued_origin(row, attachment) {
                    unknown.add(place, name, line);
                }
            }
        }
        Some("user") => {
            let content = message_blocks(row)?;
            for block in &content {
                if check("user_block", block.name) && block.name == Some("tool_result") {
                    for inner in result_blocks(row, block)? {
                        check("result_block", inner.name);
                    }
                }
            }
            let is_plain = !has_tool_result(&content) && !flag(row, "isCompactSummary");
            if is_plain && let Origin::Unknown(place, name) = user_origin(row, &content) {
                unknown.add(place, name, line);
            }
        }
        Some("assistant") => {
            for block in message_blocks(row)? {
                if check("assistant_block", block.name) && block.name == Some("advisor_tool_result")
                {
                    check("result_block", advisor_result(row, &block)?.name);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) struct Identity {
    pub(super) session_id: String,
    pub(super) native_session_id: String,
    pub(super) file: String,
    pub(super) is_agent: bool,
}

// A Claude fork can start with a verbatim prefix of the original transcript.
// Require both the recorded fork and a graph edge at each change of session.
fn fork_id(rows: &[Row]) -> Option<&str> {
    let mut current = None;
    let mut seen = BTreeSet::new();
    let mut parents = BTreeSet::new();
    let mut forks = BTreeSet::new();
    for row in rows {
        let record = &row.value;
        if text(record, "type") == Some("derived-from")
            && let Some(id) = text(record, "sessionId")
            && let Some(links) = record.get("sessions").and_then(Value::as_array)
        {
            for link in links.iter().filter_map(Value::as_object) {
                if text(link, "via") == Some("fork")
                    && let Some(parent) = text(link, "id")
                {
                    forks.insert((id, parent));
                }
            }
        }
        let Some(uuid) = text(record, "uuid") else {
            continue;
        };
        if flag(row, "isSidechain") {
            return None;
        }
        let id = text(record, "sessionId")?;
        if current != Some(id) {
            if !seen.insert(id) {
                return None;
            }
            if let Some(previous) = current {
                if !forks.contains(&(id, previous))
                    || !parents.contains(text(record, "parentUuid")?)
                {
                    return None;
                }
                parents.clear();
            }
            current = Some(id);
        }
        parents.insert(uuid);
    }
    current
}

impl Identity {
    pub(super) fn of(rows: &[Row]) -> Result<Self, Error> {
        let mut sessions = BTreeSet::new();
        let mut agents = BTreeSet::new();
        let is_graph_row = |row: &&Row| row.value.contains_key("uuid");
        for row in rows.iter().filter(is_graph_row) {
            sessions.extend(identifier(row, "sessionId")?);
            if flag(row, "isSidechain") {
                agents.extend(identifier(row, "agentId")?);
            }
        }
        if sessions.is_empty() {
            for row in rows {
                sessions.extend(identifier(row, "sessionId")?);
            }
        }
        let native = match sessions.len() {
            0 => None,
            1 => sessions.first().copied(),
            _ => fork_id(rows),
        };
        let Some(native) = native else {
            return Err(Error::source(
                "UNSUPPORTED_FORMAT",
                "the source does not identify one Claude session or a linked fork",
            ));
        };
        let mut agents = agents.into_iter();
        Ok(match (agents.next(), agents.next()) {
            (Some(agent), None) => Self {
                session_id: agent.to_owned(),
                native_session_id: native.to_owned(),
                file: format!("claude:{native}:agent:{agent}"),
                is_agent: true,
            },
            _ => Self {
                session_id: native.to_owned(),
                native_session_id: native.to_owned(),
                file: format!("claude:{native}:main"),
                is_agent: false,
            },
        })
    }
}

pub(super) fn flag(row: &Row, key: &str) -> bool {
    row.value.get(key) == Some(&Value::Bool(true))
}
